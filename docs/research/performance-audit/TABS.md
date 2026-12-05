# TABS: switching document tabs (#1671)

Owner report: "changing tabs of large video/sub file is really laggy".

Source: `beta7-perf-src` at `c0a3032e0`, read only. Nothing was built or run. No timings are invented. Costs are given as formulas.

Earlier findings that this file builds on and does not repeat: AUDIO-5, AUDIO-17, SHELL-4, SHELL-6, SHELL-8, GRID-1, CORE-3, APP-3, APP-5, APP-6, FX-2, VIDEO-1, VIDEO-2, and SYNTHESIS T3, T6 and D15 (accepted). The PERF cards are now issues #1675 (PERF-0) to #1689 (PERF-14).

Symbols:
- `N`: Lines in the tab's Document. `N_ref`: Lines in the reference Document.
- `B`: bytes of the encoded script.
- `H`: undo history steps (at most 500).
- `A`: distinct actors plus distinct effects.
- `P`: problems held for the Document.
- `T`: open tabs.
- `F`: video frames (fps × seconds). `K`: keyframes. `W × H`: frame size. `R`: decoder reference frames.
- `I`: FFMS2 index bytes. It grows with `F` plus the indexed audio packets.
- `S_v`: video file bytes. `rate`, `ch`, `sec`: audio sample rate, channels and length.

---

## The switch, end to end

### Start

- `DocumentTabBar.qml:404`: `onClicked: bar.app.selectTab(index)`. Keys go through `Application::changeTab` (`application_tabs.cpp:194`).
- `Application::selectTab` (`application_tabs.cpp:208-216`) calls `m_workspace.setEditingTarget(tab)`, then `refreshViews()`.
- No step is deferred. Everything below up to step 22 runs inside that one click handler, on the GUI thread.

### Steps in order

Sync means the step runs on the GUI thread inside the click. Async means it runs later or in a helper.

| # | Step | Where | Work | Sync? |
|---|---|---|---|---|
| 1 | `encodingSuggestionChanged`, `attachmentsChanged` | `application.cpp:2796-2797` | signals; the first read per tab runs `validUtf8` (XCUT) | sync |
| 2 | Per-tab panel layout: `showTabArrangement` → `WorkspaceLayoutController::showTab` | `application_tabs.cpp:393-402`; `workspace_layout.cpp:1519-1539`, `:1468-1490` | saves the old tab's layout (`serialiseWindow`), serialises again to compare, and calls `restorePayload` (KDDW restore) when the two tabs' layouts differ. In node mode `dropNodeEffects` writes a file. | sync |
| 3 | Spell checker, autosave timer, style manager `targetRefreshed`, font catalogs, project roots | `application.cpp:2801-2813` | small | sync |
| 4 | `refreshComparison`, review, agent and inline-AI `refreshed` | `:2818-2824` | APP-3 | sync |
| 5 | Grid: `ShellController::refresh` → `LineTableModel::setDocument` for the target **and** the reference | `shell_controller.cpp:61-83`; `line_table_model.cpp:375-471` | model reset; copies every `LineRecord` into a `Row`; hidden runs, groups and generated runs; then a second `lines()` pass to count translated Lines. The filter proxy rebuilds its mapping after the reset. `O(N + N_ref)` | sync |
| 6 | `setDraft`, `setSelection`, `editor().selectionChanged()` | `:2831-2833` | `changed` on the 63 editor properties. The History panel rebuilds `historySteps` (SHELL-4), and `EditSession::history()` copies `lines()` for each step (CORE-3): `O(H × N)`, read 3 times | sync |
| 7 | Template editor and node effects `refresh()` | `:2838-2841`; `node_effects_controller.cpp:373-399`; `template_editor_controller.cpp:640-665` | a new session drops all their caches (node cache, previews, owners) and reloads the graphs (FX-2) | sync |
| 8 | `editor().setDocument` → `rebuildLists()` + `refresh()` | `line_editor_controller.cpp:78-94`, `:2564-2581` | one `QString` per actor and effect for each Line, `QStringList::contains` (a linear scan), collator sort: `O(N × A)` | sync |
| 9 | Problems `keepOnly`, `syncBuiltInProblems`, language servers `sync` | `:2846-2849` | cached per Document and revision, so the switch is cheap here | sync |
| 10 | Row marks, frame marks, find reset | `:2850-2853` | `O(P)` | sync |
| 11 | Style manager `documentEdited`, kanji timer, QC notes, Problems list `documentEdited` | `:2855-2861`; `problems_controller.cpp:267-306` | the Problems list cache holds one Document only, so every switch misses: `lines()` copy, `rowsOf`, copies all held problems, then 12-key maps per problem (APP-5). Styles panel recount if open (APP-6) | sync |
| 12 | `refreshVideo` → `switchTabMedia` → `leaveTabMedia` | `application.cpp:3087-3101`; `application_tabs.cpp:491-502` | saves the old tab's position; clears `videoScript` and `videoRevision` | sync |
| 13 | `video->resetForTarget()` → `VideoSession::close()` | `video_controller.cpp:231-238`; `video_session.cpp:157-200` | **closes the video every time**, even when the next tab uses the same file. Sends `Close` to the helper. Drops the timeline, keyframes and the shown frame. | sync, plus helper |
| 14 | `enterTabMedia` → `openVideo(media.video)` | `application_tabs.cpp:504-555`; `video_controller.cpp:342-370` | probe → `Open` (step 23); the audio is closed when the next tab's audio is a different file | sync to post |
| 15 | `showTabTimecodes` | `application_timecodes.cpp:97-106` | `timecodesChanged`, `keyframesChanged` | sync |
| 16 | `visualTools().refresh()` | `application.cpp:3114` | small | sync |
| 17 | `showVideoSubtitles` | `application.cpp:2952-2998` | `setVideoFonts` (the leases differ when the tabs' attached fonts differ); whole-script encode `O(N)`; `setSubtitles` → `LibassRenderer::prepare`: hash `O(B)`, then a track-cache hit, or a new libass engine plus `ass_read_memory` `O(B)` when the font key changed (TABS-5) | sync |
| 18 | `setMatrix`, active line times, `followActiveLine` | `:3118-3130` | small | sync |
| 19 | `refreshAudio` | `application.cpp:1900-1930` | two `lines()` copies and one span per Line: `O(N)` | sync |
| 20 | Status bar, `refreshInactiveViews` | `:2864-2875` | other windows only when their tab changed | sync |
| 21 | `emit tabsChanged()` | `:2876` | `DocumentTabBar.syncTabs` with an `O(T²)` JS match and `windowTabs` rebuilt per read (SHELL-8), Matroska, presence, and 15 other `onTabsChanged` handlers (13 dialog and tool files, 2 in Main.qml) | sync |
| 22 | `m_apiHost->observe()` | `api_host.cpp:134-165` | `documentsChanged` event to plugins | sync |
| — | QML after the handler returns | `Main.qml:2380-2389`, `:1266-1275` | `tabShown` → `callLater(restoreTabScroll)`; `arrangementSwapped` → reference dock, `callLater(placeOriginal)`; the grid repaints with cold row caches (GRID-1) | next frame |
| 23 | Video helper: `Probe` then `Open` | `media_helper.cpp:389-420`, `:178-269`; `ffms_indexed_source.cpp:139-266` | `Probe`: `FFMS_CreateIndexer` (format open). `Open`: `FFMS_CreateIndexer` again, `FFMS_ReadIndex` of the `.ffindex` file (`O(I)`), `FFMS_IndexBelongsToFile`, `FFMS_CreateVideoSource` (one decode thread, VIDEO-7), decode frame 0, then a reply carrying all `F` PTS values and the keyframes. The host converts each PTS (`mulDiv`) and rebuilds the timeline. | async (helper) |
| 24 | Video `Ready` | `application.cpp:1612-1671`; `application_video*.cpp` | about 20 `changed` listeners (VIDEO-2); resolution and matrix checks run again; editor timebase; **keyframes file read from disk + a second full `refreshViews()`** when the tab has one (TABS-7) | sync, on the event |
| 25 | Seek to the tab's saved position | `application_tabs.cpp:434-446` | decode from the previous keyframe to the target frame; first frame shown | async (helper) |
| 26 | `followVideoInAudio` → `openFromVideo` | `application.cpp:1932-1957`; `audio_box.cpp:207-223`, `:289-296` | the audio helper opens the file again, **reads the same `.ffindex` again**, makes an audio source, reuses the `.w64` cache, then rescans every sample for peaks in GUI-thread chunks before the waveform shows (AUDIO-5). In "Load audio into RAM" mode it decodes the whole track again. | async, with GUI chunks |

### Cost as a formula

GUI thread, inside the click:

```
T_sync ≈ c1·(N + N_ref)            grid copy and reset (5)
       + c2·N                      translated count (5)
       + c3·H·N   (×3 reads)       history steps (6), when the History panel exists — it always does today (SHELL-1)
       + c4·N·A                    editor lists (8)
       + c5·(N + P)                Problems list (11)
       + [Styles open] c6·N        (11)
       + c7·N + c8·B               encode + hash (17)
       + [font key differs] (E_engine + c9·B)   libass engine + ass_read_memory (17)
       + c10·N                     audio spans (19)
       + 2·L_json + [layouts differ] R_dock      layout (2)
       + T²                        tab bar (21)
       + [graph Lines] FX-2 reload (7)
```

Video helper, before the first video frame:

```
T_video ≈ 2·O_format + c11·I + hash(file ends) + D_init + D_frame0 + c12·F (PTS reply) + g·D_frame (seek, g = frames from the keyframe)
        + [index name collision] full re-index: read S_v, demux F frames and the audio packets (TABS-3)
```

Audio, before the waveform:

```
T_audio ≈ O_format + c11·I + A_init + read(rate·ch·2·sec) + peaks over rate·sec samples, in GUI-thread chunks   (AUDIO-5)
        + [RAM mode] full decode of sec
```

For the harness scenario (2 h, 1080p at 23.976 fps, 48 kHz stereo): `F = 172,627`, the PTS reply is `F × 8 = 1,381,016` bytes, the audio rescan reads `48,000 × 2 × 2 × 7,200 = 1,382,400,000` bytes, and the peak table is `48,000 × 7,200 / 64 = 5,400,000` bytes (AUDIO-17's formula). These are counts from the formulas, not timings.

---

## Findings

Ranked by inferred share of the switch time, largest first. The order is a reading of the code: PERF-0 must confirm it.

### TABS-1: every tab switch closes the video and opens it again, even when both tabs use the same file

- **Where:**
  - `src/app/application.cpp:3087-3101` (`switchTabMedia`: `media.video->resetForTarget()` unless `keepVideoOnEnter`).
  - `src/ui/video_controller.cpp:231-238` (`resetForTarget` → `m_session.close()`).
  - `src/app/application_tabs.cpp:532-544` (`keepVideo` is true only when `keepVideoOnEnter` was set; then `own.video->openVideo(media.video)`).
  - `src/app/application_tabs.cpp:294` (`keepVideoOnEnter` is set only by `replaceTarget`).
  - `src/application/video_session.cpp:73-200` (`open`, `close`).
  - `src/helpers/media/media_helper.cpp:178-269` (`open`), `:389-420` (`probe`).
- **What happens:**
  - `switchTabMedia` always calls `resetForTarget()`, which closes the session and sends `Close` to the helper. The helper drops its `FFMS_VideoSource` and index (`source = {}` on the next `Open`).
  - `enterTabMedia` then calls `openVideo` with the tab's path. The open filter sends `Probe`, and the source sends `Open`.
  - `Open` makes a new indexer, reads the `.ffindex` from disk, checks it against the file, makes a new video source, decodes frame 0, and sends all `F` frame times and the keyframes back.
  - The host rebuilds `m_streamStarts`, the timeline and the colour state. The tab's saved position is then sought, which decodes from the keyframe before it.
  - The same path does **not** short-circuit. Two tabs on one raw (a dialogue script and a typesetting script, the common case) pay the full reopen on every switch.
  - What the user sees: the video pane drops its frame and shows "Indexing <file>…" (`VideoController::status`, state `Opening`) on every switch, then the frame comes back. Audio follows (TABS-2).
- **Evidence:**
  - Proven: the unconditional `resetForTarget`, the reopen, the helper steps, the per-frame PTS reply and the second seek.
  - Proven: the helper process stays alive (`ensureHelper` reuses a `Ready` host, `ffms_indexed_source.cpp:104-132`). So there is no process restart. The cost is the FFMS2 work.
  - Inferred: this is the largest part of "click → first video frame" for a 2 h 1080p file. `FFMS_ReadIndex` decompresses an index that grows with `F` and the audio packets, and the seek decodes up to a GOP on one thread (VIDEO-7).
- **Impact:** high. It runs on every switch with video, and the user sees it as a blank, "Indexing" video pane.
- **Measure:** two tabs, each a 50k-line script plus a 2 h 1080p video. Variant (a): both tabs use the same video. Variant (b): each tab has its own video. Ping-pong 10 times. Metrics: click → first presented video frame (presenter probe); helper `Open` count; bytes read by the helper (`/proc/<pid>/io`). Not covered in `tests/perf`.
- **Fix sketch:**
  1. Local, no memory cost: in `switchTabMedia`/`enterTabMedia`, treat "next tab's video path == the shown path and the state is `Ready`" like `keepVideoOnEnter`. Then only seek to the tab's saved position, and reset the per-tab overlays (offer, timecodes, keyframes) without closing the source. This fixes variant (a) completely, and its audio too (TABS-2).
  2. Deeper, for variant (b): a **video source cache** in the media helper. `Open` keeps up to `K` `Source`s keyed by path (an LRU). A new `Select(path)` command swaps the active one. The host keeps the `SourceTimeline` (PTS, keyframes, geometry, colour) per path, so a warm switch sends no PTS list and rebuilds no timeline. Memory per warm source: see "Keeping state warm" below.
- **Risk:**
  - The per-tab timecodes (`setFrameTimes`) and keyframes (`pendingKeyframes`) must apply to the kept source. Today the reopen resets them implicitly.
  - `video.openAtActiveLine` and the pending tab seek both seek after `Opening` (`application_video_timing.cpp:161-172`, `application_tabs.cpp:434-446`). Without a reopen, only the tab seek should run.
  - The association offer (`showAssociationOffer`) runs inside the same branch. Keep it.
  - Collides with #1660 (MKV fonts on video open): if fonts load on open, a skipped reopen must still swap the tab's fonts. Collides with #1691 (64 MiB frame) and PERF-7 (#1682) in `media_helper.cpp`.
- **Rust:** no. It is orchestration across Qt objects and the helper protocol.

### TABS-2: the audio is reopened and fully rescanned on every switch, also when both tabs share one video

- **Where:**
  - `src/app/application.cpp:1932-1957` (`followVideoInAudio`: on `Opening`, `audioFollowedVideo.clear()`. On `Ready`, `openFromVideo`).
  - `src/application/audio_box.cpp:207-223` (`openFromVideo` → `close()` and reopen, with no "same path and track" test), `:289-296` (the same `.ffindex` name).
  - `src/helpers/media/media_helper.cpp:462-487` (`openDisplayAudio` reads the index again).
  - `src/app/application_tabs.cpp:546-552`.
- **What happens:**
  - Different audio files: covered by AUDIO-5. `enterTabMedia` calls `openAudio`, and the whole cache is rescanned for peaks.
  - **New:** for audio that comes from the video, TABS-1's reopen moves the video through `Opening` → `Ready`. `followVideoInAudio` then calls `openFromVideo` again, even for the same file and track. `AudioBox::openFromVideo` always closes and reopens.
  - **New:** the audio helper is a second process (`WindowMedia::audioHelper`, `application.cpp:1589`). It reads the same `.ffindex` that the video helper just read. So each switch parses the index twice.
  - What the user sees: the waveform goes to its progress state and comes back only after the full rescan (AUDIO-5's gate on `m_finished`).
- **Evidence:** proven: the chain and the missing short-circuit. The rescan cost is AUDIO-5's formula: `rate × ch × 2 × sec` bytes read, one chunk per event-loop turn.
- **Impact:** high in the harness scenario: a 2 h track means about 1.38 GB re-read per switch (formula above) before the waveform shows.
- **Measure:** the TABS-1 scenario. Metric: click → first waveform paint; GUI busy time during the rescan. Run "Load audio into RAM" on and off. Not covered.
- **Fix sketch:**
  - Local: TABS-1 fix 1 removes the reopen for same-video tabs. Also add an early return in `AudioBox::openFromVideo` and `open` when the path, track and delay match the loaded audio and the state is `Ready`.
  - Deeper: D15's `AudioLibrary`, already accepted. A tab switch becomes a lookup. PERF-9 (#1684) owns it. This file only adds the "same video" path and the duplicate index read to its scope.
- **Risk:** ADR 0025 (D15 note). Playback position and selection stay per tab.
- **Rust:** no for the wiring. PeakPyramid: see AUDIO-5.

### TABS-3: two videos with the same file name in different folders re-index each other on every switch

- **Where:**
  - `src/application/audio_box.cpp:143-150` (`legacyIndexName`: base name without extension + `_<track>.ffindex`; the folder is ignored).
  - `src/app/application.cpp:2745-2750` (`indexFile`), `:1498-1500` (`m_indexDir` = `<settings folder>/Indices`).
  - `src/helpers/media/media_helper.cpp:115-137` (`readIndexFile`: `FFMS_IndexBelongsToFile` fails for the other file, so it returns null), `:202-210` (full `FFMS_DoIndexing2`, then `writeIndexFile` over the same name).
  - `src/application/audio_box.cpp:114-122` (`legacyAudioCacheName`, also the base name only) and `:322-337` (`newIndex` forces a new audio cache).
- **What happens:**
  - Tab A has `/raws/Show - 01.mkv`. Tab B has `/encode/Show - 01.mkv`. Both map to `Indices/Show - 01_<track>.ffindex`.
  - Switching to B reads A's index. `FFMS_IndexBelongsToFile` rejects it. The helper indexes B's whole file and overwrites the index. `newIndex` is true, so the audio cache `Show - 01_track…ch_0.w64` is rewritten too.
  - Switching back does the same for A. Every switch is a full index plus a full audio decode.
  - What the user sees: a progress bar for the full index on every switch, the same wait as the first open of the file.
- **Evidence:**
  - Proven: the name ignores the folder; the index is rejected and rewritten; `newIndex` forces the audio cache to be rebuilt.
  - Inferred: how often users hit it. Fansub projects often keep a raw and an encode with the same name in separate folders. With TABS-1 fixed by a source cache, it would still hit on every cold open.
- **Impact:** high when it hits (full index + full audio decode per switch, `O(S_v)`), none otherwise.
- **Measure:** two tabs whose videos have the same name in different folders. Count `FFMS_DoIndexing2` runs (helper stderr or a progress-event counter) over 10 switches. Not covered.
- **Fix sketch:** local. When the index file exists and does not belong to this file, use a second name with a short hash of the full path, for example `<name>_<track>_<hash8>.ffindex`. Do the same for the `.w64` cache. Keep the plain name as the first choice, so legacy-written indexes are still found.
- **Risk:** legacy reads the same folder. Check that legacy ignores unknown names there, and include the new names in `deleteOldAudioCache` trimming. The `.w64` layout does not change.
- **Rust:** no.

### TABS-4: single-slot caches and whole-Document passes on the GUI thread before the grid can paint

- **Where:**
  - Grid: `line_table_model.cpp:375-471`, `shell_controller.cpp:61-83` (GRID-1).
  - History: `edit_session.cpp:597-612` (CORE-3), `HistoryPanel.qml:66-83` (SHELL-4).
  - Editor lists: `line_editor_controller.cpp:2564-2581`, called from `setDocument` (`:78-94`) on every switch.
  - Problems list: `problems_controller.cpp:267-306`: one `(document, revision)` slot.
  - Node effects and template editor: `node_effects_controller.cpp:373-393`, `template_editor_controller.cpp:640-665`: a new session clears every cache.
  - Audio spans: `application.cpp:1900-1930`.
- **What happens:**
  - Each step above holds state for **one** Document. A tab switch is always a miss, so each one redoes its whole-Document work. Step list rows 5, 6, 7, 8, 11 and 19.
  - **New, not in any area file:** `rebuildLists` makes two `QString`s per Line and tests `QStringList::contains`, a linear scan, for each one: `O(N × A)`. It then sorts with a `QCollator`. It runs on every switch, not only on edits.
  - **New framing:** the controllers' caches are keyed on "the current session", so even an unchanged Document misses after an A → B → A round trip. The reading-problems, effects-problems, language-server and API caches are already per Document (`reading_problems.cpp:92-118`, `language_servers.cpp:482-496`, `api_host.cpp:153-165`). That shows the pattern works here.
  - What the user sees: the grid and editor update only after all of this, so the click feels stuck before anything changes.
- **Evidence:**
  - Proven: each pass and its single-slot key.
  - Inferred: `H × N` from the History panel is the largest term once history is long. It is bounded by 500 × N `lines()` pointer copies, read 3 times.
- **Impact:** high on 50k-Line scripts. The cost is `O(H·N + N·A + N + P)` per switch, all synchronous.
- **Measure:** two 50k-Line tabs, no video, 500 undo steps in each. Time `refreshViews` per switch, split by callee (Tracy zones or perf). Not covered; add `app.tab_switch.50k` to PERF-0.
- **Fix sketch:**
  - Local: `rebuildLists` with a `QSet<QString>` (or a `flat_hash_set` of `string_view`) and a cache keyed by `(document, revision)`. Or build it lazily when the actor or effect drop-down opens.
  - Local: key the Problems list, node effects and template editor caches by Document in a small map. Keep the last `K` tabs (see the policy below).
  - Covered elsewhere: CORE-3's `history()` fix (PERF-1 #1676) and SHELL-4's `HistoryModel` (PERF-4 #1679). Grid: keep one `GridRows` per warm tab and swap the model the view reads (PERF-4 phase 2) instead of resetting it.
- **Risk:** the `// MUST KILL: must run after editor().setDocument above` ordering (`application.cpp:2854`). Node and template editors commit pending work on session change (`commit()` in `template_editor_controller.cpp:644`); keep that on switch.
- **Rust:** no.

### TABS-5: the switch re-encodes the whole script, and different attached fonts throw away libass's track cache

- **Where:**
  - `src/app/application.cpp:3092-3093` (`switchTabMedia` clears `videoRevision` and `videoScript`), `:2952-2998` (`showVideoSubtitles`), `:3058-3085` (`setVideoFonts`), `:3000-3018` (attached-font leases per Document).
  - `src/backends/libass_renderer.cpp:57-58` (`kTracks = 3`, `kTrackBytes = 128 MiB`), `:103-160` (`Engine`, `keyOf`, `reuse`, `show`), `:192-248` (`prepare`).
- **What happens:**
  - The good part, proven: `LibassRenderer` already keeps the last 3 parsed tracks (up to 128 MiB of script bytes) per engine. A switch back to an unchanged tab hashes the script, finds the track and skips `ass_read_memory`.
  - Still paid on every switch: the whole-script encode (`rendererScript`, `O(N)`) and the hash (`O(B)`), because the per-tab script is not kept. This is VIDEO-1's encode, paid at switch time.
  - **New:** the engine key holds each font lease's pointer (`keyOf`). The attached fonts are leased per Document. When two tabs have different attached fonts, each switch makes a **new engine**:
    - `ass_library_init`;
    - `ass_add_font` for every font;
    - `ass_renderer_init`;
    - `ass_set_fonts(..., ASS_FONTPROVIDER_AUTODETECT, ...)`, which sets up the system font provider again;
    - `ass_read_memory` over the whole script.
  - The old engine and its 3 cached tracks are freed (`previous.reset()`). So the track cache never helps between such tabs.
  - All of it runs inside the click, on the GUI thread.
- **Evidence:**
  - Proven: the key, the rebuild, the cache drop and the clear of `videoScript`.
  - Inferred: typesetting scripts often carry attached fonts, so tabs with different fonts are common. The October measurement in SYNTHESIS §0 puts `ass_read_memory` on a 90k-event file at 217–272 ms on the GUI thread. That is an old build, so it shows the order of magnitude only.
- **Impact:** medium. It is a large one-off per switch when fonts differ, and `O(N + B)` otherwise.
- **Measure:** two 50k-Line tabs with different attached fonts, plus a video. Count `LibassRenderer::prepare` calls that build a new engine (`engineIdentity()` changes), and time `prepare` per switch. `subtitles.prepare.G` in PERF-0 is the closest planned case.
- **Fix sketch:**
  - Local: keep up to 2 engines keyed by the font key, in an LRU, instead of one. Or keep one engine and `ass_add_font` the union of the warm tabs' fonts, since libass looks fonts up by name. Measure both.
  - Local: keep the last encoded script and its revision **per tab** (move `videoScript` and `videoRevision` from `WindowMedia` into `TabMedia`), so a switch back skips the encode and the hash.
  - Deeper: PERF-3 step 3's `SubtitleFeed` (#1678) holds one live track per Document. Make it "one per warm tab" from the start.
- **Risk:**
  - Font lookup must stay per tab: a font attached to tab A must not render in tab B. Font union fails that test, so the LRU of engines is the safer choice.
  - `subtitleFontsReloads()` in the key must still invalidate everything.
  - Collides with #1660 (MKV fonts) and PERF-3 (#1678).
- **Rust:** no.

### TABS-6: the per-tab panel layout serialises the whole dock tree twice per switch, and restores it when the tabs differ

- **Where:** `src/ui/workspace_layout.cpp:1519-1539` (`showTab`), `:1461-1466` (`shownArrangement` → `tabPayload` → `serialiseWindow`), `:1468-1490` (`showArrangement`: `arrangement.payload != serialiseWindow()` → `restorePayload`), `:1088-1110` (`restorePayload`: `QJsonDocument::fromJson`, KDDW `restoreLayout`, `fitFloatingLayouts`, `refreshDockConstraints`, `keepFloatingPanelsOnScreen`), `:1351-1359` (`dropNodeEffects` → `writeAtomically`).
- **What happens:**
  - Each switch serialises the layout once to save the old tab's arrangement, and once more to compare. Each `serialiseWindow` runs KDDW's serialiser, then `toStored` parses and re-serialises the JSON (SHELL-6's three passes).
  - When the payloads differ, KDDW restores the whole layout. Any splitter or floating change in one tab makes the payloads differ. Docks are re-parented and resized, so the grid, video and audio items all relayout.
  - In node-effects mode, `dropNodeEffects` writes the node layout file synchronously.
- **Evidence:**
  - Proven: two serialises per switch, the compare, the restore branch and the write.
  - Inferred: the restore cost grows with the open docks. It is one of the slow steps when it runs, and a no-op when the layouts match.
- **Impact:** medium when tabs have different layouts, low otherwise.
- **Measure:** two tabs with different layouts (one in Translation). Time `showTab` per switch, and count `restorePayload` calls. Not covered.
- **Fix sketch:**
  - Local: compare by a layout revision bumped on KDDW layout-change signals, not by serialising. Serialise only when the layout changed since the last save.
  - Local: when only splitter sizes differ, set the sizes rather than doing a full restore. That needs a KDDW API check first.
  - Local: write the node layout file on the autosave path, not inside the switch.
- **Risk:** the Translation start and the file-stored layout (`kLayoutInFile`) must keep working. PERF-10 (#1685) and SHELL-6 touch the same file.
- **Rust:** no.

### TABS-7: a tab with a keyframes file re-reads it after each reopen, and runs `refreshViews()` a second time

- **Where:** `src/app/application_tabs.cpp:536-537` (`own.pendingKeyframes = media.keyframes`), `src/app/application.cpp:1663-1672` (on `Ready`, `openKeyframes`), `:5106-5131` (`QFile::readAll`, `parseKeyframes`, `video.setKeyframes`, `refreshViews()`).
- **What happens:**
  - Because TABS-1 reopens the video, the keyframes file is read from disk and parsed again when the video is ready.
  - `openKeyframes` then calls `refreshViews()`. That repeats every step from 1 to 22 for the same tab: the grid reset, history, the editor and the Problems list.
  - `followVideoInAudio` then rebuilds the audio keyframe marks (`O(K)`).
- **Evidence:** proven: the chain and the second `refreshViews()`.
- **Impact:** medium. For tabs with a keyframes file it doubles TABS-4's synchronous cost.
- **Measure:** the TABS-4 scenario with a keyframes file on both tabs. Count `refreshViews` per switch: 2 today.
- **Fix sketch:** local. Keep the parsed keyframes in `TabMedia` (`std::vector<int>`, `K × 4` bytes) and re-apply them without the read. Call `refreshVideo()` and the keyframe-marks update instead of `refreshViews()`. TABS-1 fix 1 removes it for same-video tabs.
- **Risk:** the file may change on disk. Keep the read on explicit open and on reload.
- **Rust:** no.

### TABS-8: one switch fires each broad signal several times

- **Where:**
  - `VideoController::changed`: `resetForTarget`, `openVideo`, `VideoSession::close` → `notify`, `open` → `notify`, progress, then `Ready`. About 20 C++ listeners (`application.cpp:1612-1705`, `application_video*.cpp`) and 13 QML properties each time (VIDEO-2).
  - `LineEditorController::changed`: 63 properties, emitted by `selectionChanged()`, then `refresh()` from `setDocument`, then once more in TABS-7's second pass (SHELL-4).
  - `tabsChanged`: from `refreshViews`, and again from `trackTabMedia` when the video path is reported (`application_tabs.cpp:413-416`). Each one runs `DocumentTabBar.syncTabs` (SHELL-8) and 15 other `onTabsChanged` handlers.
  - `AudioController::changed`: close, opening, loading, then per scan chunk (AUDIO-5).
- **What happens:** the same QML bindings re-evaluate several times for one click. Some of them rebuild lists (History, Problems, tabs).
- **Evidence:** proven: the emit sites. Inferred: the share. QML profiling attributes it.
- **Impact:** low to medium. It adds to TABS-4 and grows with open panels.
- **Measure:** the QML profiler over one switch: binding evaluations and `windowTabs` calls.
- **Fix sketch:** coalesce. With TABS-1 fixed, most video `changed` emits disappear. The rest belongs to VIDEO-2 (PERF-6 #1681), SHELL-4 and SHELL-8 (PERF-4 #1679).
- **Risk:** none beyond those cards.
- **Rust:** no.

### TABS-9: the video-ready checks run again on every reopen

- **Where:** `src/app/application.cpp:1649-1662` (`resolutionCheckedVideo.clear()` on `Opening`, then `checkVideoMatrix()`, `checkResolution()`, `checkLayoutResolution()` on `Ready`), `:6584-6620`; `application_video.cpp:41-51` (`rememberRecentVideo`); the analytics `mediaOpened` event (`application.cpp:1624-1635`).
- **What happens:**
  - TABS-1's reopen clears the "already checked" path. So every switch runs the resolution, matrix and layout-resolution checks again, adds the file to Recent again, and sends one more analytics `mediaOpened` event.
  - `checkResolution` emits `resolutionMismatch` whenever the script and video sizes differ. It may ask the same question again on each switch. Whether the QML side suppresses a repeat was not checked.
- **Evidence:** proven: the clear on `Opening` and the calls on `Ready`. Inferred: the repeated prompt and the inflated analytics counts.
- **Impact:** low for speed. It is a behaviour and analytics side effect of TABS-1.
- **Measure:** two tabs whose script resolution differs from the video. Switch 5 times and count `resolutionMismatch` emits and `mediaOpened` events.
- **Fix sketch:** goes away with TABS-1. Otherwise, remember the checked path per tab.
- **Risk:** none.
- **Rust:** no.

### TABS-10: per-window copies that a per-tab design would hold once

- **Where:** `WindowMedia::videoScript` (`application.h:1453`, a full copy of `B` bytes); the libass track cache (up to 3 tracks); `LineTableModel` rows copied from the Document (GRID-8, CORE).
- **What happens:**
  - Today the window holds the current tab's encoded script once in `videoScript`. The renderer holds up to 3 more copies as parsed tracks.
  - The grid holds a second copy of every Line.
  - Moving these to per-tab warm state (TABS-1, TABS-4, TABS-5) must not multiply them. The policy below gives the budget.
- **Evidence:** proven: the copies. The memory formula is in the next section.
- **Impact:** low today. Medium once warm tabs are added without a budget.
- **Measure:** RSS after opening the two harness tabs, and after 10 ping-pongs. Watch the growth per switch.
- **Fix sketch:** PERF-1's shared Lines make grid rows cheap. Keep `videoScript` only until PERF-3's feed lands.
- **Risk:** none.
- **Rust:** no.

---

## Keeping state warm per tab

What could stay alive per tab and be swapped instead of rebuilt. The memory is a formula per warm tab.

| State | Today on switch | Keep warm as | Memory per warm tab | Notes |
|---|---|---|---|---|
| Video source (helper) | closed and reopened (TABS-1) | helper-side `Source` LRU keyed by path; tabs on the same path share one entry | `≈ I` (index in memory) `+ R × W × H × 1.5` (decoder references, YUV 4:2:0) `+ W × H × 4` (BGRA output) `+` decoder and swscale state | The helper is a separate process: its RSS doesn't show in the app's RSS. Measure both. |
| Video timeline (host) | rebuilt from the PTS reply | `SourceTimeline` per path | `≈ F × 8 × c` (PTS, stream starts, timeline; `c` ≈ the number of copies, about 3) `+ K × 4` | 2 h at 23.976 fps: `F × 8 = 1,381,016` bytes per copy |
| Audio data | closed, reopened, rescanned (TABS-2, AUDIO-5) | D15 `AudioLibrary` entry | disk mode: peaks `rate × sec / 64` (5.4 MB for 2 h at 48 kHz) plus the cache in the page cache, not RSS. RAM mode: `rate × ch × 2 × sec` (1.38 GB for 2 h stereo) | RAM-mode samples must count against the budget. Peaks are cheap enough to keep for every tab. |
| libass track | kept by the 3-track LRU unless fonts differ (TABS-5) | engine LRU by font key, plus the 3-track cache | `≈ c × B` per parsed track (events, text and styles; `c` to be measured) plus each engine's fonts | Already bounded at 128 MiB of script bytes per engine |
| Encoded script | cleared, then re-encoded | per-tab `(revision, bytes)` | `B` | Drop it once PERF-3's feed holds the track |
| Grid rows | model reset and deep copy (GRID-1) | one `GridRows` per warm tab; swap the model the view reads | today `N × (sizeof(Row) + Line heap)` ≈ a second copy of the Document. With PERF-1's shared Lines: `N × (pointer + row flags + caches)` | Keeps the measure, shown-text and spell caches warm too |
| Editor lists, Problems list, node and template state | recomputed (TABS-4) | small per-Document maps keyed by revision | `A` strings; `P` entries; graph JSON | Small |
| Layout | serialised twice, maybe restored (TABS-6) | already per tab (`m_tabs[tab].arrangement`) | layout JSON bytes | Only the compare needs fixing |

**Proposed policy:**
- A per-window **warm set**: the current tab plus the last `K − 1` tabs, in LRU order, with a byte budget.
- Default `K = 2`. That covers ping-pong between two tabs, the reported case. Pick the budget from PERF-0's RSS numbers, not from a guess. Make it a fraction of physical RAM, with a floor of "current tab only".
- Count against the budget:
  - the helper's sources (read the helper's RSS);
  - RAM-mode audio samples;
  - parsed libass tracks;
  - grid rows.
- Peaks, timelines and small per-Document lists are always kept, since they are small and grow with time, not with the budget.
- Evict the least recently shown tab first, then the largest item first within it (RAM audio, then the video source, then the grid rows).
- Tabs that share a video or audio path share one entry, counted once.
- Seam: one `WarmTabs` module per window. Interface: `enter(DocumentId)`, `leave(DocumentId)`, `evict(bytes)`, and `bytes()`. Adapters for the video source cache, the `AudioLibrary`, `SubtitleFeed`/libass, and `GridRows` register their entries with it.
  - Today the tab-media logic is spread across `switchTabMedia`, `leaveTabMedia`, `enterTabMedia`, `trackTabMedia`, `keepTabAudio`, `refreshViews` and six controllers' "session changed" branches. Behind one interface, each fix lands in one place (leverage), and each adapter keeps its own reuse rule (locality).

## What could be async

| Step | Today | Proposal |
|---|---|---|
| Grid model (5) | sync reset + deep copy | swap a warm `GridRows`: `O(1)`; cold tabs build on a worker from PERF-1's immutable snapshot, then swap in |
| History steps (6) | sync `O(H·N)` | CORE-3 fix (store `activeRow` per step), or build only when the panel is shown |
| Editor lists (8) | sync `O(N·A)` | lazy, on drop-down open; cached by revision |
| Problems list (11) | sync `O(N + P)` + QVariant maps | per-Document cache; rebuild only when the panel is live (APP-5) |
| Encode + `prepare` (17) | sync, GUI thread | per-tab script cache; a cold `prepare` on the render worker, with the frame shown when the track is ready |
| Layout (2) | sync serialise ×2, sometimes restore | revision compare; restore stays sync (KDDW needs the GUI thread) |
| Video (23–25) | async in the helper, but the pane is blank meanwhile | keep the last presented frame of each warm tab and show it at once; skip the reopen (TABS-1) |
| Audio (26) | async open, GUI-thread rescan chunks | `AudioLibrary` lookup; PeakPyramid for cold opens (AUDIO-5) |
| Keyframes (24) | sync file read + a second `refreshViews` | kept per tab (TABS-7) |

The target for the click: steps 1–22 shrink to swaps and small `O(changed)` work. The grid and editor show the new tab in the next frame. Video, audio and panels fill in after it.

## Harness scenario

- **Name:** `app.tab_switch.50k_2h` (add to PERF-0 #1675).
- **Setup:** one window and two tabs. Each tab holds the generated 50,000-Line G script with 500 undo steps and one attached font (different per tab), and its own 2 h 1080p video (23.976 fps, 48 kHz stereo audio taken from the video). Disk audio cache, release build, vx11.
- **Variants:**
  - (a) both tabs use the same video;
  - (b) different videos;
  - (c) different videos with the same file name in two folders (TABS-3);
  - (d) "Load audio into RAM" on;
  - (e) tabs with different layouts (TABS-6).
- **Run:** prime with 2 switches, then 10 timed ping-pongs.
- **Metrics per switch:**
  - click → first frame of the full UI. Record each milestone: grid painted, editor filled, video frame presented, waveform painted. "Full UI" is the last of the four.
  - GUI-thread busy time inside `selectTab`, split by the step numbers above (Tracy zones).
  - Helper commands sent (`Open`, `Probe`, `OpenDisplayAudio`) and helper bytes read (`/proc/<pid>/io`).
  - `refreshViews` count, `LibassRenderer` engine builds and `restorePayload` calls.
- **Memory:** app RSS and each helper's RSS after the priming switches and after the 10 ping-pongs. The difference per switch must be about 0.
- **Coverage today:** none. `tests/perf` has `core_perf`, `subtitle_perf`, `spelling_perf` and `ui_perf`, and none of them switches tabs.

## Against the PERF cards

| Finding | Already covered | New here |
|---|---|---|
| TABS-1 video reopen | PERF-7 (#1682) covers seek and framing cost, not the reopen | **New.** The unconditional close and reopen, the same-path case, and the helper source cache |
| TABS-2 audio reopen | AUDIO-5 and AUDIO-17 in PERF-9 (#1684), D15 | **New detail:** same-video tabs reopen too (via `followVideoInAudio`); the index is parsed twice per switch |
| TABS-3 index name collision | — | **New.** A full re-index plus audio decode per switch |
| TABS-4 single-slot caches | GRID-1, CORE-3, SHELL-4, APP-5, FX-2 in PERF-1/4 (#1676, #1679) | **New:** `rebuildLists` `O(N·A)`; the "one Document per cache" pattern as the cause of misses on switch |
| TABS-5 libass on switch | VIDEO-1 encode in PERF-3 (#1678) | **New:** the font-keyed engine drops the track LRU when the tabs' fonts differ; `videoScript` is per window, not per tab |
| TABS-6 layout | SHELL-6 (5 s save) in PERF-14 (#1689) | **New:** two serialises plus a possible full restore per switch; a sync file write in node mode |
| TABS-7 keyframes | — | **New.** A disk read and a second `refreshViews` per switch |
| TABS-8 signal fan-out | VIDEO-2, SHELL-4, SHELL-8 | Only the per-switch count |
| TABS-9 ready checks | — | **New**, low: repeated checks, Recent writes and analytics events |
| TABS-10 copies | GRID-8, CORE-1 | The budget rule for warm tabs |

Proposed card: **PERF-15, Tab switch** (or a scope addition to PERF-9). Scope:
1. TABS-1 fix 1 (same path: no reopen) and TABS-7. These are small and land first.
2. TABS-3 index name.
3. `WarmTabs` with the helper source cache, a per-tab script, the engine LRU, and `GridRows` swap once PERF-4 phase 2 lands.
4. The harness scenario.

Order: steps 1 and 2 right after PERF-0. The `AudioLibrary` part stays in PERF-9. Collisions: #1660, #1691, PERF-3, PERF-4, PERF-7, PERF-9, PERF-10.

---

## Area map

| Module | Files | Depth |
|---|---|---|
| Tab bar QML | `DocumentTabBar.qml` | read the click, drag and sync parts |
| Tab wiring | `src/app/application_tabs.cpp` | read `windowTabs`, `selectTab`, `changeTab`, `replaceTarget`, arrangements, `trackTabMedia`, `leaveTabMedia`, `enterTabMedia`, `keepTabAudio` |
| Refresh fan-out | `src/app/application.cpp` | read `refreshViews`, `refreshInactiveViews`, `refreshWindowViews`, `showVideoSubtitles`, `setVideoFonts`, `attachedFontLeases`, `switchTabMedia`, `refreshVideo`, `refreshAudio`, `followVideoInAudio`, `wireMedia`, `indexFile`, `openKeyframes`, `checkResolution`, `syncBuiltInProblems`, index and cache folder setup |
| Video | `video_controller.cpp`, `video_session.cpp`, `ffms_indexed_source.cpp`, `media_helper.cpp` (open, probe, index read and write) | read those parts |
| Audio | `audio_box.cpp` (names, `open`, `openFromVideo`, `opened`, `scanNext`), `audio_controller.cpp` (open and close) | read those parts |
| libass | `libass_renderer.cpp` (`Engine`, `prepare`) | read |
| Layout | `workspace_layout.cpp` (`showTab`, `showArrangement`, `restorePayload`, `serialiseWindow`, node-effects layout) | read |
| Controllers on switch | `line_editor_controller.cpp` (`setDocument`, `refresh`, `rebuildLists`, `lineShown`), `shell_controller.cpp`, `line_table_model.cpp` (`setDocument`), `problems_controller.cpp`, `style_manager_controller.cpp`, `node_effects_controller.cpp`, `template_editor_controller.cpp`, `reading_problems.cpp`, `language_servers.cpp`, `api_host.cpp`, `matroska_controller.cpp`, `application_timecodes.cpp`, `application_video.cpp`, `application_video_timing.cpp`, `application_tab_menu.cpp` (`showAssociationOffer`) | read the switch paths |
| QML reactions | `Main.qml` (title, `currentTab()`, `onTabShown`, `onArrangementSwapped`, `onTabsChanged` handlers), `SearchTool.qml` | read those parts |

**Only skimmed:** `refreshComparison`, the review and agent `refreshed()` calls, `refreshFrameMarks`, `followActiveLine`, `visualTools().refresh()`, `kanjiTimer().documentEdited()`, `qcNotes->documentEdited()`, `refreshPresence`, the 15 other `onTabsChanged` handlers, KDDW internals, and FFMS2 internals (`FFMS_ReadIndex`, `FFMS_CreateVideoSource`, `FFMS_CreateAudioSource`).

## Top 5

1. **TABS-1:** every switch closes and reopens the video in the helper (probe, index read, new source, frame 0, `F` PTS values, seek), even for the same file.
2. **TABS-2:** the audio follows: reopened, the index read a second time, and the whole cache rescanned before the waveform shows. That includes same-video tabs.
3. **TABS-3:** two videos with the same file name in different folders overwrite each other's index and audio cache, so every switch is a full re-index.
4. **TABS-4:** single-Document caches make every switch redo `O(H·N + N·A + N + P)` on the GUI thread before the grid paints.
5. **TABS-5:** the whole script is re-encoded per switch, and different attached fonts rebuild the libass engine and drop its 3-track cache.

## Rust verdict

No for this area. The tab switch is orchestration across Qt objects, the helper protocol and KDDW. The parts that would pay in Rust (PeakPyramid, the helper framing) are already listed under AUDIO-5 and PERF-7.
