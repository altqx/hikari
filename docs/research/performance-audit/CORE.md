# CORE: the subtitle document, its edits, undo, open and save

Audit for #1671. Source: `beta7-perf-src` at c0a3032e0, read only. Nothing was built or run. No timings here come from a run. Sizes are formulas, and the worked examples are arithmetic on those formulas, not measurements.

Symbols used in the formulas:

- **B**: file size in bytes. **B'**: size of an encoded script.
- **N**: Lines in the Document. **R**: all records (Lines, Styles, properties, blank lines, comments, font data lines). R ≥ N.
- **S**: undo steps kept, at most 500 (`edit_session.h:89`).
- **k**: Lines a command touches. **P**: editor property reads per `changed` signal.
- **T**: entries in the `[Aegisub Extradata]` table.
- **H**: heap bytes of one Document's strings. Text and other fields longer than the 15-byte SSO each take one heap block.
- **ρ**: `sizeof(Record)`. Counting the `LineRecord` members on 64-bit libstdc++ gives about 670 bytes. That is **inferred**: confirm it with a `static_assert` or by printing it.

---

## CORE-1: every undo step holds a full deep copy of the Document, source bytes included

- **Where:**
  - `src/application/include/hikari/application/edit_session.h:89` (`kHistoryCapacity = 500`), `:224-231` (`State { core::Document document; … Selection selection; }`), `:242` (`std::deque<State> m_states`).
  - `src/application/edit_session.cpp:378` (`core::Document next = document();` in `commit`), `:424` (`commitDraftToSelected`), `:522` (`core::Document working = document();` in `run`), `:326-343` (`pushState`).
  - `src/core/include/hikari/core/document.h:31-34` (`SourceText { std::vector<std::byte> bytes; // immutable original input }`), `:155` (`using Record = std::variant<LineRecord, …>`).
- **What happens:**
  - Each commit, command, typing burst, API write and macro copies the whole `Document`. That is the source byte vector (B), every `Section::records` vector (R × ρ), every heap string (H), the extradata table, and the selection's `std::set`.
  - Then `recordTouched` → `linesTouched` builds a hash map of all N old Lines (`edit_session.cpp:185-226`). `run` also calls `core::groupBreaks`, which builds three more N-sized hash maps (`line_groups.cpp:72-99`), and `hasLines`, which walks every Line (`edit_session.cpp:21-28`).
  - How often:
    - each Enter or leaving a Line;
    - each grid command, plugin/API write (`src/api/write_operations.cpp:479`) and AI edit;
    - in the Karaoke preset, every typing pause of 300 ms (`Main.qml:5266-5292` → `LineEditorController::commitTyping` → `commitDraftToSelected(..., amending)`). With `amending`, the copy and `linesTouched` still run (`edit_session.cpp:328-333`).
  - What the user sees:
    - RSS grows with every edit until 500 steps;
    - each commit costs a full copy, so Enter and every command lag on big files;
    - a plugin that makes k edits through the API pays k full copies.
- **Evidence:**
  - **Proves:** the copies at the lines above. `SourceText` is a plain `std::vector`, and only the loaders write it (`ass_load.cpp:852`, `srt.cpp:111`, `line_formats.cpp:160`). The 500 cap counts steps, not bytes. Undo and Redo only move the cursor (`edit_session.cpp:546-569`), so they are cheap.
  - **Infers:** RSS at steady state ≈ (S + 1) × (B + R × ρ + H + |selection| × ~48). Worked example, arithmetic only: B = 10 MB and R = 60,000 gives ≈ 10 MB + 40 MB + H per step, so about 25 GB at 500 steps before H. Real sessions often stop far below 500 steps. Karaoke typing reaches 500 fastest.
  - The 2026-11-18 Rust audit named this too (its §2.1 note). Today's code is unchanged.
- **Impact:** high. It is the largest memory cost in the app on big files, and it is paid on every commit.
- **Measure:**
  - Generate the `core_perf` script at 50k Lines (`tests/perf/core_perf.cpp:16-33`), plus a 5 MB embedded-font variant.
  - Run 100 `EditSession::commitDraft` calls, each changing one Line. Record the time per commit (p50/p95) and the heaptrack peak, and RSS after 100 and after 500 commits.
  - No benchmark covers this. `tests/perf` has only `core.ass_load.50k_lines` for core.
- **Fix sketch:**
  - Step 1, local: hold the source as `std::shared_ptr<const std::vector<std::byte>>` inside `SourceText`. Copies then share it. This removes B per step at once. `DocumentBuilder` stays the only writer.
  - Step 2, a deeper module: Lines stored as `std::shared_ptr<const LineRecord>` (or a chunked persistent vector), copy-on-write in `editLine`. A step then copies pointers, not records. That is O(R) pointer copies, or O(chunks) with chunks.
  - Step 3: `linesTouched` gets the touched ids from the mutation calls instead of diffing two whole Documents.
  - Owner decision Q785 already wants "undo shares unchanged lines". Because #1311 is now Future, step 1 and step 2 can land in C++ now.
- **Risk:**
  - `stepDocument(step)` (`video_matrix.cpp:37`) and the history panel read old steps. Sharing keeps them working.
  - The source bytes must stay immutable after load. Today that holds.
  - No format change. Lua/plugin API unchanged.
  - Collides with #859 (`.hss`, beta.8), which adds generated Lines to the Document, and with #1664 (big-file open), which builds the first step.
- **Rust:** later. Q785 moves the Document with `EditSession` in one step. The sharing fix should not wait for it.

## CORE-2: live editing with video copies and re-encodes the whole Document on every keystroke

- **Where:**
  - `src/app/application.cpp:2153-2165` (`LineEditorController::changed` → `m_editRefresh->start()`, a 0 ms timer), `:3104-3117` (`refreshVideo` → `showVideoSubtitles`), `:2952-2998` (`showVideoSubtitles`).
  - `src/ui/line_editor_controller.cpp:2753-2778` (`draftDocument`: `core::Document document = s->document();`).
  - `src/app/application_translation.cpp:40-43` (`rendererScript` → `encodeAss(..., {.renderer = true})`).
  - `src/application/video_session.cpp:202-215` (`setSubtitles` → `m_renderer.prepare`), `src/backends/libass_renderer.cpp:229` (`ass_read_memory`).
  - The same chain runs during a visual-tool drag: `src/ui/visual_tools_controller.cpp:810-835` → `src/application/visual_tools.cpp:343-345` (`core::Document out = document;`), then `applyTo` with one `editLine` per staged Line (`:331-341`).
- **What happens:**
  - With a video open and live editing on (the default, `application.cpp:2122`), each keystroke does four things:
    1. copies the Document (B + R × ρ + H);
    2. encodes the whole renderer script (B');
    3. compares it byte for byte with the last one (`script != activeMedia().videoScript`);
    4. hands it to libass, which parses the whole script again.
  - How often: per keystroke, coalesced to one per event-loop turn. During a visual drag, once per pointer move that changes the gesture.
  - What the user sees: typing lag in big files whenever video is open, which is the normal subbing setup. Drag lag in the visual tools.
- **Evidence:**
  - **Proves:** the copy, the full encode, the byte compare and the `ass_read_memory` call at the lines above. `showVideoSubtitles` re-encodes whenever a draft exists (`draft || …` at `:2984`).
  - **Infers:** the work per keystroke is O(B + R) twice (copy and encode), plus libass's own O(B') parse. `videoScript` also keeps one more B' copy per window, only for that compare.
- **Impact:** high. It is the most frequent big-file cost a user feels, and it grows with file size.
- **Measure:**
  - 50k-Line generated script and any short video. Type 20 characters in the text field.
  - Record time per keystroke from `textEdited` to the end of `refreshVideo`, with a `QElapsedTimer` in a test build or a perf trace, and allocations per keystroke with heaptrack.
  - No benchmark covers this. `subtitles.heavy.*` in `tests/perf/subtitle_perf.cpp` times rendering only, not `prepare`.
- **Fix sketch:**
  - Local:
    - drop `draftDocument()`. Add an overlay to the encoder: `encodeAss(document, options, const LineRecord *replacing)`, which writes the draft in place of its Line. That removes the copy.
    - compare `(revision, draft change)` instead of bytes, and drop the `videoScript` copy.
  - Deeper module: a "renderer script" module that caches each Line's encoded event text by `changeVersion`, rebuilds only edited events, and hands libass only the changed events (`ass_flush_events` plus `ass_process_chunk`) instead of a full `ass_read_memory`. The libass half belongs to the VIDEO audit.
- **Risk:**
  - The renderer output must stay byte-identical. `encodeAss` with `.renderer = true` has TLMode and held-Line rules (`ass_save.cpp:194-300`). Use the current encoder as the oracle.
  - No API change.
- **Rust:** later. The encoder walks the C++ Document. A cxx seam per keystroke would add the very marshalling cost this finding removes.

## CORE-3: `EditSession::history()` is O(S × N), and it runs on every commit and on every keystroke

- **Where:**
  - `src/application/edit_session.cpp:597-612`: for each step, `m_states[i].document.lines()` builds an N-pointer vector to find `activeRow`.
  - Callers:
    - `src/api/events.cpp:180-193` (`Api::documentChanged`, called from `ApiHost::observe` at `src/app/api_host.cpp:160-163` whenever the revision moves; `ApiHost` always exists, `application.cpp:820`);
    - `src/ui/line_editor_controller.cpp:2293-2320` (`history`, `historySteps`), which are `Q_PROPERTY … NOTIFY changed` (`line_editor_controller.h:63-65`) and are read by `HistoryPanel.qml:66-83`;
    - `src/api/undo_groups.cpp:14-19`;
    - `src/app/review_controller.cpp:548`, `:558`.
- **What happens:**
  - Every commit or undo makes `Api::documentChanged` build all S vectors of N pointers, only to read one step name. This happens even when no plugin listens.
  - While the History panel shows, every `changed` signal (each keystroke) rebuilds the full list. `historySteps` never uses `activeRow`.
  - What the user sees: commit and undo lag that grows with history length × file size, and typing lag while the History panel is open.
- **Evidence:**
  - **Proves:** the loops and callers above. `history()` takes no shortcut.
  - **Infers:** the work per call is S × (one allocation of 8N bytes + N compares). Arithmetic only: S = 500 and N = 50,000 gives 25 M pointer writes and 200 MB of short-lived allocation per call.
- **Impact:** high. It is easy to hit with ordinary editing once history fills, and it is cheap to fix.
- **Measure:** 50k Lines and 500 committed steps. Time one `commitDraft` together with `ApiHost::observe`, and time `LineEditorController::historySteps()`. No benchmark covers this.
- **Fix sketch:** local.
  - `Api::documentChanged` reads `m_states[m_cursor].name` through a new `stepName(cursor)`.
  - `HistoryStep::activeRow` is computed lazily, or stored in `State` when the step is pushed. The row is known then.
  - `historySteps` stops calling `history()`.
- **Risk:** none for formats. The `document.changed` event payload stays the same, so the API stays at version 1.
- **Rust:** no. It is a small algorithm fix.

## CORE-4: batch edits are O(k × N), because each per-id mutation rescans the Document

- **Where:**
  - The mutations, each a linear scan from the first section: `src/core/ass_load.cpp:464-477` (`editLine`), `:479-497` (`insertLineAfter`), `:530-543` (`insertLineBefore`), `:560-569` (`removeLine`, also an O(R) `vector::erase`), `:776-787` (`setLineText`).
  - The loops that call them, one call per touched Line:
    - `shift_times.cpp:460-474` (Shift Times);
    - `find_replace.cpp:1250-1258` (Replace all);
    - `grid_commands.cpp:253-258` (Delete);
    - `grid_commands.cpp:161-172` (Duplicate);
    - `grid_clipboard.cpp:159-168` (Paste);
    - `text_commands.cpp:704-712`;
    - `edit_session.cpp:426-486` (`commitDraftToSelected`: editing a field with many Lines selected);
    - `visual_tools.cpp:331-341`;
    - also `tag_removal.cpp:53`, `style_manager.cpp:379`, `grid_filtering.cpp:41`, `kanji_timer.cpp:1888-1894`, `interpolate.cpp:741`, `video_analysis.cpp:371`, `center_times.cpp:47`, `grid_split.cpp:217-313`, `spell_checker.cpp:774`.
- **What happens:**
  - Select all, then Shift Times, Delete, Replace all, change Style or paste many rows. Each touched Line triggers a scan from the top.
  - Delete and paste also shift the record vector by ρ-sized moves at each step.
  - How often: once per batch command.
  - What the user sees: a hang of seconds or more on big files for ordinary "select all" actions.
- **Evidence:**
  - **Proves:** the nested loops at the lines above.
  - **Infers:** compares ≈ k × N / 2. Delete-all and paste of k Lines move ≈ k × R records of ρ bytes each.
  - Good linear bulk operations already exist and are used only by macros: `editLines`, `removeLinesIf`, `arrangeLines` (`ass_load.cpp:571-750`; `macro_transaction.cpp:270-292`).
- **Impact:** high. It hangs common commands on large files.
- **Measure:** 50k Lines, select all. Time Shift Times by 1 s, Delete, Replace all of one letter, and Paste of 50k copied rows. Measure the command wall time inside `EditSession::run`. No benchmark covers this.
- **Fix sketch:**
  - Local: rewrite each loop with `editLines` / `removeLinesIf` / `arrangeLines`, keyed by a hash set or map of ids.
  - Deeper: add batch mutations to the Document interface: `editLines(const absl::flat_hash_map<LineId, Fn>&)` and `insertLines(after, std::vector<LineRecord>)`. Add an id → position index (see CORE-5), so the single-id calls become O(1) to find.
- **Risk:**
  - Insert order and `ChangeMark` rules must stay as they are. `arrangeLines` documents its placement rules.
  - Undo names are unchanged. No format change.
- **Rust:** no. It is an interface fix inside the C++ Document.

## CORE-5: the Document has no index, so every lookup by id or row is O(N), and the editor does many per keystroke

- **Where:**
  - `src/core/ass_load.cpp:19-27`: `lines()` allocates a fresh N-pointer vector on each call. There are 299 call sites under `src/`, and 43 of them loop over it to find one id.
  - The keystroke path:
    - `edit_session.cpp:272` (`editDraft` → `hasLine` → `lines()`);
    - `:304`, `:312` (`draftText`, `draftRecord` → `findLine` → `lines()`);
    - `application.cpp:2160` (`shell().setDraft(session->draftRecord())`).
  - `src/ui/line_editor_controller.cpp:96-102` (`record()` → `sessionRecord()` `:669-680`, a scan plus a `LineRecord` copy). It is called at 67 places in the file. The class has 63 `Q_PROPERTY … NOTIFY changed` (`line_editor_controller.h`), and `refresh()` emits `changed` on each edit (`:844-862`).
  - In TLMode with tag carrying, `record()` → `withoutCarry` → `carry` → `core::readOriginalTags` parses the Line's override tags again on every call (`line_editor_controller.cpp:104-143`).
  - `src/core/style.cpp:256-279`: `decodeStyles` walks all R records and parses every Style line again. Three `NOTIFY changed` getters call it on each read: `styleNames`, `styleMargins`, `alignmentMixed` (`line_editor_controller.cpp:2516-2610`).
- **What happens:**
  - Each keystroke costs about P × (8N-byte allocation + N compares + one `LineRecord` copy + one tag parse in TLMode), plus 3 × O(R) style decodes.
  - What the user sees: typing lag that grows with N, even without video.
- **Evidence:**
  - **Proves:** the scans and the `NOTIFY changed` declarations.
  - **Infers:** the exact P, because it depends on which properties QML reads. A good pattern already exists: `carryStyles()` caches by `(document, revision)` (`line_editor_controller.cpp:146-160`).
- **Impact:** high on big files, since it is per keystroke. This overlaps the UI audit, which owns the controller side.
- **Measure:** 50k Lines and no video. Type 20 characters. Time `LineEditorController::edit` through the end of `refresh()` and the QML property re-reads, and count heap allocations. No benchmark covers this.
- **Fix sketch:** a deeper module. Give `Document` a small lookup interface:
  - `const LineRecord *line(LineId) const`;
  - `std::optional<std::size_t> row(LineId) const`;
  - a `lines()` view that does not allocate.
  - Back them with an id → (section, index) hash kept current by the mutations, or rebuilt lazily after a structural edit.
  - Cache `decodeStyles` by revision, the same way `carryStyles` does.
  - In the editor, compute `record()` once per `refresh()` and keep it until the next one.
  - The 43 hand-written scans then become one call each. That gives leverage, and locality of any later fix.
- **Risk:** the index must stay correct across `arrangeLines`, `moveLine` and the loaders. `LineId` is unique only within one Document (`edit_session.h:95-98`). No format change.
- **Rust:** no. The index lives where the Document lives.

## CORE-6: extradata lookups are linear, so load and every save or autosave are O(N × T) on files with many extradata entries

- **Where:**
  - `src/core/extradata.cpp:132-135` (`entryOf`: `std::ranges::find` over the whole table), `:210-218` (`resolveExtradata`), `:365-393` (`planExtradata`: `resolveExtradata` per Line, plus `idOf` scanning `table` and `plan.added`), `:121-130` (`idAboveAllNamed`).
  - Load: `src/core/ass_load.cpp:897-908` (`resolveExtra`).
  - Save: `src/core/ass_save.cpp:140` (`planExtradata` for every non-renderer encode). That covers the user save (`document_files.cpp:268`) and autosave (`application.cpp:4521`).
- **What happens:**
  - Each Line that carries extradata ids looks every id up by a linear scan of the table.
  - Files where many Lines carry their own entry have T ≈ N: Aegisub fold data, karaoke source and generated tokens (`kKaraSourceKey` and `kKaraFromKey`), and the perspective and motion tools.
  - How often: per open, per save, and per autosave tick.
  - What the user sees: slow open and slow save on karaoke-templated and Aegisub-folded files. Autosave stalls the GUI thread (CORE-8).
- **Evidence:**
  - **Proves:** the linear scans.
  - **Infers:** cost ≈ (Lines with ids) × (ids per Line) × T. Whether real files reach T ≈ N needs a sample: count `[Aegisub Extradata]` entries in real karaoke releases.
- **Impact:** medium. It is quadratic on a real class of files, but only those.
- **Measure:** generate 20k Lines, each with one unique `_aegi_folddata` or `hikari kara` entry. Time `loadAss` and `encodeAss`. Extend `core_perf` with this case.
- **Fix sketch:** local. Build an `absl::flat_hash_map<uint32_t, const Extradata*>` once per call in `resolveExtra` and `planExtradata`, and a value → id map for `idOf`.
- **Risk:** id reuse and order must stay as they are. Byte-exact tests exist (`extradata` has 25 cases).
- **Rust:** yes, with the codec (Track A step 3). Fix it in C++ first, since it is a one-line hash-map change.

## CORE-7: every record costs as much as a full Line, so blank lines, comments and font data take about ten times their size

- **Where:**
  - `src/core/include/hikari/core/document.h:72-121` (`LineRecord`: 11 `std::u8string`s, an optional string, 3 vectors, optionals) and `:155` (`std::variant<LineRecord, StyleRecord, PropertyRecord, FormatRecord, OpaqueRecord>`).
  - `src/core/ass_load.cpp:981` (each other line becomes an `OpaqueRecord`).
  - `src/core/ass_attachments.cpp:327-357` (`addAttachment`: one `OpaqueRecord` with its own heap string for each 80-character uuencoded line).
- **What happens:**
  - A `std::variant` is as large as its largest member. An `OpaqueRecord` holds 64 bytes of payload, but it occupies ρ ≈ 670 bytes (inferred).
  - A 5 MB embedded font is about 5 MB × 4/3 / 80 ≈ 87k data lines, which take ≈ 87k × ρ of records.
  - An attached font also adds 87k heap strings.
  - Every one of these is copied on every undo step (CORE-1).
- **Evidence:**
  - **Proves:** the variant layout and that every line becomes a record.
  - **Infers:** the value of ρ, from the member count; confirm it with `sizeof`.
- **Impact:** medium alone. It multiplies CORE-1 and the grid copy (CORE-9).
- **Measure:** load a script with 5 MB of `[Fonts]` data. Compare heaptrack's peak after `loadAss` with B. Then repeat after 10 commits.
- **Fix sketch:**
  - Local: hold the large alternatives by pointer (`std::variant<std::unique_ptr<LineRecord>, …>` or a `std::shared_ptr<const LineRecord>` from CORE-1 step 2). `OpaqueRecord`, `PropertyRecord` and `FormatRecord` then stay small.
  - Deeper: keep embedded `[Fonts]`/`[Graphics]` data as one opaque record per attachment (one span, or one shared byte block for added attachments), not one record per text line.
- **Risk:** `ass_attachments.cpp` and the encoder iterate those records line by line (`mergeContinuations`, `fontsLines`). Byte-exact round trips must hold. The `ass_save`/`attachments` tests are the oracle.
- **Rust:** later. It changes the Document layout, which moves with Q785.

## CORE-8: save and autosave copy and encode on the GUI thread; save also re-reads the file and keeps extra copies

- **Where:**
  - `src/application/edit_session.cpp:641-652` (`prepareSave` returns `SaveSnapshot{document(), …}`, a full copy).
  - `src/application/document_files.cpp:256-276` (`withActiveLine`, `applyProjectGarbage`, `encodeSubtitle` on the calling thread), `:325-326` (`m_reader.read(plan.destination)` and a byte compare with `knownBytes`), `:333-335` (`Pending{…, plan.bytes, …}` copies the encoded bytes before `m_writes.write(…, std::move(plan.bytes))`).
  - `src/app/application.cpp:4505-4552` (autosave: `withActiveLine(session->document(), …)` takes a copy, then `encodeSubtitle`, both on the GUI thread; only the file write goes to `FileWriteQueue`).
  - `src/application/recovery_store.cpp:262-264` (one more `std::string` copy, then `contentOf` reads the generation back to verify it, on the worker).
- **What happens:**
  - Save: Document copy (B + R × ρ + H) + encode (B') + synchronous file read (B) + compare + a second B' copy in `Pending`. Peak ≈ 2B + 2B' + R × ρ + H on top of the open Document.
  - Autosave: copy + encode every interval while the Document is dirty, on the GUI thread.
  - What the user sees: a stall on Ctrl+S, and a periodic hitch while typing in big files.
- **Evidence:**
  - **Proves:** the copy, the encode and the read run in these functions. The file write itself runs on a worker thread (`posix_file_port.cpp:79-83`).
  - **Infers:** that `startSave` runs on the GUI thread. That is from the call chain; confirm it with a trace.
- **Impact:** medium. It happens once per save and once per autosave tick, and the stall scales with B.
- **Measure:** 50k Lines. Time `DocumentFiles::prepareSave` + `startSave`, and time `Application::autosave`, on the GUI thread, with heaptrack's peak during save. No benchmark covers this.
- **Fix sketch:**
  - Local:
    - move `plan.bytes` into `Pending` and keep one copy only;
    - replace `knownBytes` with (size, mtime, 64-bit hash), and compare a streamed hash of the file instead of holding B;
    - with CORE-1's shared Lines, the snapshot copy becomes cheap, and the encode can then run on a worker from that immutable snapshot.
  - Deeper: one "durable writer" module (the earlier audit's Track A step 4) owns encode-off-thread, compare and write for save, autosave and recovery.
- **Risk:**
  - External-change detection must still refuse a changed file. Hash collisions are negligible, but #1562 (source control reloads) relies on this check.
  - The order of `markSaved`/`amendActiveLine` must stay.
- **Rust:** yes for the writer (Track A step 4), with a byte oracle on the written file. No for the snapshot.

## CORE-9: the Document is also held as a second and third copy outside the history

- **Where:**
  - `src/application/document_files.cpp:117`, `:129`, `:147`: `knownBytes` copies the source bytes (B) per open Document and keeps them for the save check (CORE-8).
  - `src/ui/line_table_model.cpp:375-401`: `Row { core::LineRecord line; … }` copies every Line into the grid model. `beginResetModel` on every `ShellController::refresh` (`shell_controller.cpp:61-77`, from `refreshViews` `application.cpp:2826`) drops all per-row caches (`measures`, `shownText`, `spellMarks`). The reference Document gets the same treatment.
  - `src/app/application.cpp:2992-2994`: `videoScript` keeps the last renderer script (B') per window.
- **What happens:**
  - Steady memory per open Document ≈ B (knownBytes) + N × (sizeof(Row) ≥ ρ) + H_lines (grid) + B' (renderer copy), on top of CORE-1.
  - Each commit rebuilds the grid copy in full.
- **Evidence:**
  - **Proves:** the copies.
  - **Infers:** the effect on RSS, which the UI and VIDEO audits should confirm from their side.
- **Impact:** medium. It is mostly memory, plus a full grid rebuild per commit.
- **Measure:** open the 50k-Line script. Compare RSS after open with B + one Document. Time `LineTableModel::setDocument` per commit (`ui.grid_paint` exists, but no benchmark times `setDocument`).
- **Fix sketch:**
  - `knownBytes` → hash (CORE-8).
  - Grid rows hold `std::shared_ptr<const LineRecord>` from CORE-1 step 2, or `LineId` + a pointer into the current step. On commit, use `linesTouched`'s set for `dataChanged`/row inserts instead of a reset. The UI audit owns this.
  - `videoScript` → revision key (CORE-2).
- **Risk:** the grid's row identity and selection rules (ADR 0003, the painted grid). Collides with #1667 (minimap, beta.8), which reads the grid model.
- **Rust:** no.

## CORE-10: selection plumbing rebuilds N-sized vectors per click and per arrow key, and one case is O(N²)

- **Where:**
  - `src/app/application.cpp:3959-3968` (`gridSelection()` copies every LineId into a vector and copies `shell().displayedLines()`, on each click and Shift+arrow); `src/app/application_reference.cpp:189-196` (the same for the reference grid).
  - `src/application/grid_selection.cpp:12-22` (`documentIndex`/`displayedIndex`: `std::find`), `:36-58` (`displayedFrom`: when the origin Line is hidden, a loop over displayed rows calls `documentIndex` each time, which is O(D × N)), `:80-83` (`shiftKey` rebuilds `std::set` from the range).
  - `src/application/include/hikari/application/edit_session.h:22-30` (`Selection::selected` is a `std::set<LineId>`). It is copied into each history `State` (`edit_session.cpp:337`) and in each `GridSelection` call (`Selection s = current;`).
  - `src/app/api_host.cpp:157-167`: `ApiHost::observe` compares and copies the whole `Selection` on every `refreshViews`.
- **What happens:**
  - Clicks and arrow keys cost O(N), plus O(k log k) set copies. A filtered grid whose active Line is hidden costs O(D × N) per key.
  - Select all puts N set nodes into every later history step.
- **Evidence:**
  - **Proves:** the loops.
  - **Infers:** about 48 bytes per set node on 64-bit libstdc++.
- **Impact:** medium. It is per input event, but linear except for the filtered case.
- **Measure:** 50k Lines, filter to 1k shown, then hide the active Line (fold or filter) and press Shift+Down. Time `extendSelection`. Also time `clickLine` with no filter. `ui.grid_filter.select_all_toggle.50k_lines` covers only the model side.
- **Fix sketch:**
  - Local: `GridSelection` takes `row(LineId)` lookups from CORE-5 instead of vectors, and the shell keeps its displayed index map.
  - Store `selected` as a sorted `std::vector<LineId>` or an interval list, which select-all and ranges make small.
- **Risk:** the selection rules (`grid_selection.h` comments) and the plugin `selection.changed` event (API v1) must stay the same.
- **Rust:** no.

## CORE-11: srv3 export is O(N²) on karaoke and copies the Document three times

- **Where:**
  - `src/core/export_srv3.cpp:119-147`: `Document chosen = document;`, then `encodeAss(chosen, {.renderer = true})`, then `toUtf16`, then `withoutAttachments` (another copy), then `srv3FromAss` parses the ASS text again.
  - `src/core/srv3_ass.cpp:1116-1132` (`emulateKaraokeForSimultaneousLines`: `std::any_of` over all Lines for each karaoke Line).
  - `src/core/srv3_ytt.cpp:543-557`, `:576`, `:356` (mid-vector inserts in loops).
- **What happens:** exporting a big karaoke file to YouTube timed text does O(K × N) overlap checks. The export holds four forms of the script at once.
- **Evidence:**
  - **Proves:** the loops and copies.
  - **Infers:** the inserts are pointer moves (`LinePtr`), so they cost little next to the `any_of`.
- **Impact:** low. It is a one-off export and blocks only while it runs.
- **Measure:** export 20k karaoke Lines to srv3 and time `exportSrv3`. The `export` tests have no perf case.
- **Fix sketch:** local. Sort by start time once and sweep for overlaps. It must stay byte-identical to YTSubConverter, and FMA stays off (`src/core/CMakeLists.txt:5-8`).
- **Risk:** byte parity with YTSubConverter. The 14 srv3 cases are the oracle.
- **Rust:** yes. srv3 import and export is Qt-free, parses untrusted XML, and writes bytes a byte oracle can check (Track A step 3). Port it and fix the sweep in the same step.

## CORE-12: the encoder pays per-record overheads

- **Where:**
  - `src/core/ass_save.cpp:98-101` and `:254`: a `RecordEnd { std::function<void()> run; }` is built for every record. Its lambda captures several references, which is more than libstdc++'s 16-byte small buffer, so it needs one heap allocation per record (**inferred** from the capture count).
  - `:132-136`: `append` does a `push_back` per byte.
  - `:285-300`: a renderer TLMode Line makes two full `LineRecord` copies to write its original and translation lines, and `:317-376` do the same on save.
  - `src/core/srt.cpp:245`, `:268`: `text.find(u8"\\N")` restarts from position 0 after each replace, so it is O(L²) per cue.
- **What happens:** constant-factor cost on every renderer encode (per keystroke with video, CORE-2), every save and every autosave.
- **Evidence:**
  - **Proves:** the code shapes.
  - **Infers:** the allocation counts.
- **Impact:** low alone, medium together with CORE-2.
- **Measure:** add `core.ass_save.50k_lines` and `core.ass_save.renderer.tlmode.50k_lines` to `core_perf`, with heaptrack allocation counts.
- **Fix sketch:** local.
  - Replace `RecordEnd` with a scope guard holding a plain lambda (template), or with explicit code at each `continue`.
  - Use `sink->insert(end, ptr, ptr + n)`.
  - Add `assLineText(line, overrides)` to write the original and translation without copying the record.
  - Make the SRT replace continue from `p + nl.size()`.
- **Risk:** byte-exact output. The `ass_save` and `srt` tests are the oracle.
- **Rust:** later. It goes with the Document (see CORE-2).

## CORE-13: the open path parses well, but holds the file up to three times and can parse it three times

- **Where:**
  - `src/core/ass_load.cpp:852`: `Loader` copies the input span into `SourceText`.
  - `src/application/document_files.cpp:117`: `activate` copies those bytes again into `knownBytes`. The reader's own vector is alive during `stage`.
  - `src/core/subtitle_load.cpp:21-39`: an `.ass` file with no Lines (a style-only template) is parsed as ASS, then SRT, then the line formats.
  - `src/core/ass_load.cpp:1038`: `splitAll(view, ',')` splits the whole event, text included, into a vector of views, so each comma in the text adds an entry. TLMode pairs split the original again (`:1116`).
  - `:878`: `m_spans` holds one `SourceSpan` (24 bytes) per physical line until load ends.
- **What happens:**
  - Peak at open ≈ 3B + R × ρ + H + 24 × (physical lines).
  - Parsing itself is linear.
- **Evidence:**
  - **Proves:** the copies and the fallback order.
  - `core.ass_load.50k_lines` covers the parse time only.
- **Impact:** low to medium. Open is one-off, but #1664 targets a 100 MB file, where 3B is 300 MB.
- **Measure:**
  - The #1664 fixture (200k Lines, about 100 MB): heaptrack peak during `DocumentFiles::stage` + `activate`, and time per stage as #1664 asks.
  - Also a style-only `.ass` to confirm the triple parse.
- **Fix sketch:** local.
  - The loader takes ownership: `loadAss(std::vector<std::byte>&&)`.
  - `knownBytes` becomes a hash (CORE-8).
  - `parseEvent` splits only the first 9 commas and takes the rest as text.
  - `loadSubtitle` remembers that the ASS headers were found and skips the SRT and line-format fallbacks.
- **Risk:** the fallback order is a compatibility decision. Keep it whenever ASS headers are absent. Collides with #1664 (beta.8), which moves `stage` to a worker; do these changes with it.
- **Rust:** yes. The loader is the best first codec piece: bytes in, a flat record list out, and the byte oracle is "unchanged Document encodes to its input" plus the legacy-observation fixtures.

## CORE-14: smaller items

- **CORE-14a, `WriteCoordinator` keeps every permit forever.** `src/application/write_coordinator.cpp:53` and `:103-115` never erase. `hasActivePermit` (`:36-42`) scans every permit ever granted on each save request. Impact: low. It grows by one entry per save. Fix: erase on `complete`. Rust: no.
- **CORE-14b, `wordDiff` holds an (a+1) × (b+1) table.** That is up to 2²⁰ × 8 bytes = 8 MB per call (`src/application/word_diff.cpp:9`, `:60-61`). The grid caches the result per row (`line_table_model.cpp:317-334`). Impact: low. Fix: Myers diff, or two rows plus Hirschberg. Rust: no.
- **CORE-14c, `Document::setHikariProperty`/`projectGarbage` rebuild `embeddedData` and rescan all sections.** They do it per call (`ass_load.cpp:131-189`, `:221-290`), and `applyProjectGarbage` calls them about 14 times per save (`document_files.cpp:292-315`). Impact: low (O(sections × keys)).
- **CORE-14d, `loadSubtitle`'s `found()` calls `lines()` for each attempt.** Negligible.

---

## Design: the shallow modules and the deeper ones that would concentrate the fixes

1. **`core::Document` is shallow for reads.**
   - Its interface hands out raw `sections()` and an allocating `lines()`. So 299 call sites each walk records again, and 43 of them write their own id search.
   - The cost of "find a Line" or "list Styles" is spread across every caller, and so is any fix.
   - **Proposal:** a deeper Document read interface. Small, and each call is O(1) or allocation-free:
     - `const LineRecord *line(LineId)`;
     - `std::optional<std::size_t> row(LineId)`;
     - `LineView lines()` (no allocation);
     - `const StyleTable &styles()` (cached by revision).
   - **Seam:** behind the interface go the id → position index, the style cache and the shared Line storage (CORE-1 step 2). The loaders stay the only builders through `DocumentBuilder`.
   - Locality: CORE-4, CORE-5 and CORE-10 are then each fixed in one place.

2. **`EditSession` copies whole Documents because the Document is a value with deep members.**
   - **Proposal:** keep the `EditSession` interface exactly as it is, and change what a `State` holds.
     - Source bytes are shared.
     - Lines are shared and copy-on-write.
     - `touched` comes from the mutations, not from a diff.
     - `HistoryStep` data is computed once when the step is pushed.
   - The seam is the `State` member inside `EditSession`. No caller changes. CORE-1 and CORE-3 land in two files.

3. **The renderer script is rebuilt by its callers.**
   - `showVideoSubtitles`, `VisualToolsController::subtitles`, the template, node and layer previews and srv3 export each build a whole Document copy and encode it.
   - **Proposal:** a "render script" module:
     - its interface takes `(const Document&, overlay: changed Lines, options)` and returns a script plus a "what changed" event list;
     - inside, it caches event text per Line by `changeVersion`.
   - The seam is between `Application` and `encodeAss(.renderer)`. The libass side, an incremental track, plugs in behind it, and the VIDEO audit owns that part. CORE-2 and the drag cost in the visual tools get one fix.

4. **Save, autosave and recovery each do snapshot → encode → write their own way.**
   - **Proposal:** one durable-write module. Its interface takes `(DocumentId, immutable snapshot, destination kind)` and returns a ticket.
   - Inside: encode on a worker, a hash-based external-change check, the atomic write, and the recovery generations.
   - It matches the earlier audit's Track A step 4, and it would be the Rust seam later.

## Area map

| Module | Files read | Notes |
|---|---|---|
| Document model (`document.h`, `ass_load.cpp` mutations) | 2 | read fully |
| ASS load/save, `subtitle_load`, extradata, attachments, folds | `ass_load`, `ass_save`, `subtitle_load`, `extradata`, `ass_attachments` (5) | read; `aegisub_folds` skimmed |
| SRT, line formats | `srt` read; `line_formats` skimmed (2) | |
| Time, frames | `time`, `checked`, `frame_timeline`, `frame_shrink` (4) | skimmed; nothing per-edit or quadratic found |
| Styles | `style` (1) | read `decodeStyles`/`styleCount` |
| Tags and text | `tag_list`, `tag_transfer.h`, `text_projection.h`, `editor_syntax.h` (4) | API read; bodies of `tag_transfer`, `tag_cleanup`, `tag_commands`, `text_projection`, `editor_syntax` skimmed. They are per-line, and their callers are covered in CORE-5 |
| Import/export | `export_srv3`, `srv3_ass`, `srv3_ytt` read in part; `export`, `export_flat`, `export_ttml`, `srv3_import/xml/net/model/karaoke/options`, `lyrics_*`, `matroska`, `text_import` skimmed (17) | |
| Other core | `clipboard_rows`, `colour_space`, `editor_font_colour`, `grammar*`, `graphemes`, `karaoke_checks`, `legacy_regex`, `lua_pattern`, `snippet`, `spelling*`, `line_groups` (14) | `line_groups` read; the rest grepped for whole-document loops only |
| `src/application` session and files | `edit_session`, `edit_history.h`, `document_files`, `write_coordinator`, `word_diff`, `grid_selection`, `recovery_store` (write) (7) | read |
| `src/application` commands | `grid_commands`, `grid_clipboard`, `shift_times`, `find_replace`, `text_commands`, `visual_tools`, `macro_transaction` (7) | the mutation loops read; other command bodies not read |
| App wiring on the edit path | `application.cpp` (open, refresh, autosave, selection, video script), `api_host.cpp`, `api/events.cpp`, `api/undo_groups.cpp`, `line_editor_controller.cpp` (record, draft, history, styles), `line_table_model.cpp` (`setDocument`), `shell_controller.cpp` (`refresh`), `visual_tools_controller.cpp` (subtitles) | only the parts named in the findings |

`src/core` has 99 files and `src/application` has 383. This audit covered the document, edit, open and save paths in them, not every file.

**Only skimmed:**

- `lyrics_ttml.cpp` (2062 lines);
- `srv3_import.cpp`, `srv3_xml.cpp`, `srv3_net.cpp`;
- the `tag_transfer.cpp` body;
- `clipboard_rows.cpp`;
- `macro_transaction.cpp` beyond its bulk calls;
- `src/api/write_operations.cpp` beyond the `run` call;
- the `RecoveryStore` read paths;
- `FileWriteQueue`;
- the libass `prepare` (VIDEO);
- the grid paint (UI).

The Lua macro snapshot (how a whole Document crosses to the Lua helper) belongs to the AUTOMATION audit.

## Top 5

1. **CORE-1:** each undo step deep-copies the whole Document and its source bytes. Up to 500 copies, and every commit pays one copy.
2. **CORE-2:** with video open, each keystroke copies the Document, encodes the whole renderer script and makes libass parse it again.
3. **CORE-3:** `EditSession::history()` is O(S × N), and it runs on every commit (`Api::documentChanged`) and on every keystroke while the History panel is open.
4. **CORE-4:** select-all batch commands (Shift Times, Delete, Replace all, Paste, multi-Line field edit) are O(k × N) because each id rescans the Document.
5. **CORE-5:** the Document has no index, so the editor does O(N) scans, `LineRecord` copies and full Style decodes many times per keystroke.

## Rust verdict for CORE

- **Now (Track A step 3, after the beta.6 blockers #1214, #1272, #1229 closed):**
  - **ASS/SRT/line-format loader and the time types.** The seam: `load(bytes) → flat records with spans` over cxx, and C++ builds the `Document` through `DocumentBuilder`. Byte oracle: the 145 byte-exact legacy-observation cases, plus side-by-side "load then encode unchanged equals input" on every fixture. Add a fuzz target.
  - **srv3, TTML and KRC import and export.** These are untrusted XML and binary data with bytes out. Byte oracle on export, and fix CORE-11 in the port. Keep FMA off and no `mul_add`.
- **Later, with the Document (Q785):** the ASS encoder (it walks the C++ Document per keystroke, so an FFI walk would add cost), `EditSession`, the record layout (CORE-7) and the commands.
- **Do not wait for Rust:** CORE-1 step 1–2, CORE-3, CORE-4, CORE-5 and CORE-6 are C++ fixes of a few files each, and #1311 is Future. They give most of the speed and memory gain.
- **No:**
  - `write_coordinator` (small, no hot path);
  - `word_diff`;
  - the tag and projection helpers (per-line UTF-16 work called per keystroke from Qt; an FFI hop adds conversions);
  - `legacy_regex`/`lua_pattern` (PCRE2 stays behind its C interface either way).
