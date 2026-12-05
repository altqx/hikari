# OVERLAY: one pointer move over the video, with a visual tool active

Card: altqx/hikari#1671. Source: `beta7-perf-src` at c0a3032e0, read-only. No build, no run, so there are no timings in this file. Every cost is a formula or a count from the code.

Owner report: "the tool overlays in the video are really laggy when moving around".

This file goes deeper than VIDEO-2, VIDEO-3, VIDEO-6, VIDEO-8, CORE-2, FX-8 and the T2, T5 and T7 themes. It does not repeat them. Where a step is already covered, it says so and links the ID.

## Symbols

- **E**: pointer events delivered per second: 125 Hz for an office mouse, 500 to 1,000 Hz for a gaming mouse.
- **f**: display refresh rate (the contract uses 60 Hz).
- **N**: Lines in the script. **R**: all records (Lines, Styles, font and graphic lines, others). R ≥ N.
- **B**: source bytes of the file, embedded fonts included. **ρ**: the in-memory size of one record.
- **S**: Styles. **H**: Script Info and other header bytes.
- **T**: target Lines of the gesture (1, or the batch size).
- **K**: Lines kept by the preview trim (those near the shown time).
- **A**: pixels libass draws for the changed sign, at overlay size (video size by default).
- **P**: device pixels of the overlay item (video panel size × DPR²).
- **V**: value fields the tool shows (Scale 2, Rotation Z 3, Position 2, Perspective 6).
- **F**: video frames.
- **c**: `VisualToolsController::changed` emits per move (counted below: 3 for Scale, 4 for Drag).

## The trace: one move, drag and hover

### Drag, Scale, paused, one target (the common case)

Each step runs once per OS pointer event. Nothing is coalesced (OVERLAY-1).

1. **Qt Quick delivery.** `QQuickDeliveryAgent` handles `QEvent::MouseMove` at once: `deliverHoverEvent(...)` to every hover item, then `deliverPointerEvent(event)` (`~/.cache/w8-1109/qt/qquickdeliveryagent.cpp:1834-1850`, a Qt 6 copy). Only touch is compressed to the frame (`compressTouchEvent`, `:1687`).
2. **QML.** `MouseArea.onPositionChanged` → JS `route(2, …)` → `view.pointer(...)` (`src/ui/VisualOverlay.qml:97-100`, `:28-45`). The two `HoverHandler`s also update their `point` (`:75`, `Main.qml:6510`).
3. **`VideoViewController::pointer`** (`src/ui/video_view_controller.cpp:305-342`): `middlePan`, then `m_tools.pointer(...)`.
4. **`VisualToolsController::pointer`** (`src/ui/visual_tools_controller.cpp:880-927`): `m_view.onPicture`, then `currentWarning()` (a by-value `lines()` walk, `:1188-1207`), then `t->pointer(p, *this)`, then an unconditional `emit changed()` (`:926`).
5. **Tool step.** `ScaleTool::setVisual(true, host)` (`src/application/visual_scale.cpp:244-276`): `context(host)` builds the F-int timebase, decodes every Style and walks the Lines to find the active one (`visual_transform.cpp:639-667`, `:680-686`). Then it rewrites each target's text and calls `g->stage(...)`. Then `host.toolChanged()`.
6. **`toolChanged()`** (`visual_tools_controller.cpp:424-430`) does four things in order:
   1. `emit overlayChanged()`. The Canvas binding `shapes: tools.overlay` re-runs `overlay()` (`:1267-1316`): `currentWarning()` again, the tool's `overlay`, then a `QVariantList` of `QVariantMap`s, then `requestPaint()`.
   2. `emit changed()`. See step 9.
   3. `refreshOptions()`: builds every option as a 16-key `QVariantMap` and deep-compares the list (`:694-748`).
   4. `updatePreview()` (`:837-861`): builds a key from `stagedKey()`, `previewLines()` and `hiddenLines()`. The key changed, so it calls `previewDocument` → `Gesture::preview`.
7. **Preview Document.** `Gesture::preview` (`src/application/visual_tools.cpp:343-355`):
   1. `core::Document out = document;` copies everything: the source bytes (`SourceText` is a plain `std::vector<std::byte>`, `document.h:32-35`) and every record.
   2. `removeLinesIf` walks R records and runs `std::find` over the targets for each Line: O(R + N·T). It destroys N − K Lines.
   3. `applyTo` runs one `editLine` per staged Line. Each `editLine` walks the records (`ass_load.cpp:464-477`): T·O(R).
8. **Encode, parse, render, present.** The `setPreview` lambda (`src/app/application.cpp:2285-2292`):
   1. `setVideoFonts(...)`: `subtitleFonts` → `attachedFontsKey` walks every font record, copies three lease vectors and compares them (`:3040-3085`, `ass_attachments.cpp:206-217`).
   2. `rendererScript(*preview)`: `encodeAss(.renderer)` of the trimmed Document (fonts dropped), O(H + S + K).
   3. `VideoSession::setSubtitles` (`video_session.cpp:202-215`): `prepare` hashes the bytes and runs `ass_read_memory`, so a new `ASS_Track` per move (`libass_renderer.cpp:192-245`). Up to three tracks stay cached (`kTracks = 3`).
   4. `render()` on the GUI thread: `ass_render_frame`, then a clear and blend of the dirty rectangles (`libass_renderer.cpp:330-408`), O(A).
   5. `present()` → `VideoPresenter::present` stores the submission and calls `update()` (`video_presenter.cpp:224-251`). A newer present supersedes an older one, but the older `done` callback still runs, queued (`:229-231`, `:253-259`).
   6. `media->videoScript.clear()`.
9. **`changed` fan-out**, c times per move: from step 6.2, from step 4's final emit, and once more from step 10. Each emit re-runs:
   - `StatusBarController::refresh` (`status_bar_controller.cpp:56`, `:104-113`): rebuilds 7 strings and walks Script Info;
   - in `VisualToolBar.qml`: `valueShape` and `measureShape` (2 × `values()`), plus one `valueNamed` per visible field (V × `values()`, `:108-113`, `:281`); `targetText(tools.targetCount)` twice (`:439`, `:519`), each an O(R) walk through `BatchPicker::targets` → `hasLine` (`edit_session.cpp:15-19`); about 16 `batchCount`, 13 `railEnabled` and 12 `activeFamily` reads;
   - the warning `Label` → `warning()` → `currentWarning()` (`VisualOverlay.qml:239`);
   - `VisualLastChange.last` → `lastChange()`;
   - `MouseArea.cursorShape`;
   - `VisualHandleTip.refresh()` (cheap during a gesture: `!tools.gestureActive`).
10. **Later, queued: the present's `done` callback** calls `notify()` (`video_session.cpp:396-403`). That emits `VideoController::changed` for a paused, same-frame re-present, which reaches the VIDEO-2 fan-out:
    - about 20 C++ listeners, among them `followVideoInAudio` (an O(keyframes) compare and a path `QString`) and the node-effects `legacyTimebase()` O(F) (VIDEO-4);
    - `VideoViewController::changed` and its 15 properties;
    - the tools' frame handler (`visual_tools_controller.cpp:65-77`): `currentWarning()` twice, then `emit changed()` because the video is paused, which is step 9 again.
11. **Next frame, once.** The Canvas paints: `ctx.reset()` over P pixels, the JS shape loop, then the canvas image goes to a texture (VIDEO-3). The overlay texture uploads the dirty rectangle only (`video_presenter.cpp:98-111`). The video frame is **not** re-uploaded, because the lease is the same (`:390-392`).

The Document is never written during the drag. It is written once on release (`commitGesture`, `visual_tools_controller.cpp:354-371`). The Grid, the Line editor and the audio display are not touched per move. The audio's `setVideoFrame` has an equality guard (`audio_controller.cpp:463-469`). The editor and the Grid refresh only on release, through `m_edited` → `refreshViews()` (`application.cpp:2281-2284`).

### Drag (Position), one target

The same chain, with these differences (`visual_position.cpp:320-393`):

- `stageAll` calls `toolChanged()` (`:253`) and `pointer` calls it again at the end (`:392`). That makes 2 `overlayChanged`, 2 `refreshOptions` and 2 `updatePreview` per move, so c = 4.
- Position has no `context()` per move.
- `PositionTool::overlay` and `PositionTool::warning` each walk `lines()` once per target (`:679-740`). Per move that is about 9·T walks for warnings plus 2·T for overlays (VIDEO-3 counted this per played frame; during a drag it runs per move).

### Hover, no button

What runs depends on the tool.

- **Tools that call `toolChanged()` on every pointer event, hover included:** Drag (`visual_position.cpp:392`), Crosshair (`visual_crosshair.cpp:119`), Rectangle clip (`visual_clip.cpp:557`), Vector clip (`:809`), Vector drawing (`visual_drawing.cpp:932`) and Text on path (`visual_text_on_path.cpp:206-207`, which also rebuilds its whole preview first, FX-8). Per hover event they do steps 1–4, step 6 and step 9 twice. The `updatePreview` key comes out equal, so libass and present don't run. The Canvas repaints once per frame.
- **Tools that only hit-test on hover:** Scale, Rotate, Perspective and Gradient. Gradient calls `toolChanged` only when the cursor shape changes (`visual_gradient.cpp:465-470`). Per hover event they do steps 1–4 and one `changed` (step 9), and there is no Canvas repaint.
- **For every tool, `VisualHandleTip`** (`VisualHandleTip.qml:14-31`) calls `tools.handleAt(x, y)` on each `HoverHandler.pointChanged`, on each `overlayChanged` and on each `changed`. `handleAt` runs `currentWarning()` and rebuilds the tool's **whole** `overlay(*this)` just to hit-test it (`visual_tools_controller.cpp:1083-1091`). For Drag that is 3 to 4 full overlay builds per hover event, each T walks.

## Per-move cost as a formula

Per pointer event, drag, gesture tools:

```
W_move ≈ (15 + T)·walk(R)          // currentWarning ×7, targetCount ×6, findLine, trim, editLine ×T; each walk allocates 8N bytes
       + copy(B + R·ρ)               // Gesture::preview; N − K Lines destroyed again
       + N·T                         // std::find over targets inside the trim
       + F + S                       // context(): timebase + decodeStyles (Scale, Rotate, All tags, Shift)
       + encode(H + S + K) + parse(H + S + K)
       + raster+blend(A)             // libass on the GUI thread
       + fanout(≈20 C++ listeners + 15 view properties)
       + c·[(2 + V)·values() + ≈50 QML bindings + status bar]
```

Per displayed frame, once: `clear(P) + JS shapes + upload(P) + upload(dirty A)`.

Per displayed frame, in total: **(E / f) · W_move + W_frame**. At 1,000 Hz and 60 Hz that is about 16 moves per frame. Only the last move's render reaches the screen.

For Drag, swap `F + S` for 0 and `(15 + T)` for about `(8 + 11·T)` walks.

For **Gradient** and **Text on path** (OVERLAY-3), swap the trimmed encode and parse for `encode(B') + parse(B')` of the **whole** script, where B' is the renderer script size. Add `measure(chars)` (Gradient by-char) or `measure(U) · steps` (Text on path, FX-8).

Hover, Drag, T = 1: about `(9 + 4 + 5)·walk(R)` per event, plus one Canvas repaint per frame.

Hover, Scale: about `6·walk(R)` per event and no repaint.

**Which factor dominates.** Inferred from the formula; nothing is measured.

- **50,000-line script (G) at 1080p:** the O(R) and O(B) terms dominate. There is one full Document copy per move and about 16 walks that each allocate a 400 KB pointer vector. Arithmetic only: `sizeof(LineRecord)` is 11 `std::u8string`s, two vectors and the fields around them, so several hundred bytes. 50,000 records means tens of MB of copying and destroying per move.
- **Small script at 4K:** the libass term grows with A. A sign authored at 1080p draws at 2× scale on 4K, so about 4× the pixels, and blur grows faster than area. The overlay buffers are 4 × 33 MB (VIDEO-8 default case). The Canvas does **not** grow with the video; it grows with the panel (P).
- **Every size:** E / f multiplies everything. On Wayland (the owner runs Hyprland), Qt receives one event per `wl_pointer` frame and nothing compresses them (inferred, see OVERLAY-1). When W_move is longer than 1/E, events queue up and the handle trails the pointer. That trailing is the "laggy when moving around" the owner reports.

---

## OVERLAY-1: pointer moves are processed one by one, never coalesced to the frame

- **Where:**
  - `src/ui/VisualOverlay.qml:97-100` (`onPositionChanged` → `route`), `:28-45`.
  - `src/ui/video_view_controller.cpp:305-342`, `src/ui/visual_tools_controller.cpp:880-927`.
  - Qt: `qquickdeliveryagent.cpp:1834-1850` (MouseMove delivered at once), `:1687-1730` (only touch is compressed, in `flushFrameSynchronousEvents`).
- **What happens:**
  - Every OS mouse event runs the whole chain above. That includes the libass parse and render and the present.
  - The presenter keeps only the newest submission per frame (`video_presenter.cpp:229-231`). So at E > f, E − f renders per second are thrown away, and each one still triggers the VIDEO-2 fan-out through its `done` callback.
  - How often: E per second, 125 to 1,000.
  - What the user sees: the handle trails the pointer. The lag grows while the drag lasts, then catches up after release.
- **Evidence:**
  - **Proves:** Qt Quick does not compress mouse moves (the cited source). No HikariSub code coalesces them: `route` and `pointer` act at once, with no timer and no pending state.
  - **Infers:**
    - Platform compression: on X11, `Qt::AA_CompressHighFrequencyEvents` (default on) merges motion events only when they are already queued. On Windows, `WM_MOUSEMOVE` is merged by the OS message queue. On Wayland nothing merges them. So the owner's Hyprland setup is the worst case.
    - Backlog appears once W_move > 1/E.
- **Impact:** high. It multiplies every other finding by about E / f. It is the only factor that hurts small scripts and large ones alike.
- **Measure:** the harness scenario at the end. Inject moves at 1,000 Hz and at 125 Hz. Record moves handled per presented frame, the queue delay (event timestamp → handler start), presented-frame interval p95 and pointer → presented-position latency p95. Not covered in `tests/perf`.
- **Fix sketch:** local, in `VisualToolsController`.
  - `pointer(kind = Move)` stores the latest event and asks for one frame (`QQuickWindow::requestUpdate`, or handle it in `QQuickWindow::afterAnimating`, which runs once per frame on the GUI thread).
  - Press, Release, Leave, Wheel and DoubleClick first flush any pending Move, then run at once, so order and the release position stay exact.
  - Freehand strokes (Vector clip and drawing) need every sample. For them, hand the batch of samples since the last frame to the tool in one call (`QPointerEvent::points()` history, or a small vector kept by the controller).
- **Risk:**
  - Freehand smoothing and point spacing must stay identical. Test with `visual_clips_workflow.cpp` and the drawing tests.
  - UI tests that send a move and read the result synchronously need a flush (`tools.flushPointer()` for tests).
  - Collides with #1672 (wheel resize in the same `VideoViewController::pointer`).
- **Rust:** no. This is Qt event plumbing.

## OVERLAY-2: each drag move copies the whole Document to build a one-frame preview

- **Where:** `src/application/visual_tools.cpp:343-355` (`Gesture::preview`), `:331-341` (`applyTo`); `src/core/ass_load.cpp:571-583` (`removeLinesIf`), `:464-477` (`editLine`); `src/ui/visual_tools_controller.cpp:810-828` (`previewDocument`), `:837-861` (`updatePreview`).
- **What happens:**
  - `core::Document out = document;` copies B source bytes and R records. Then `removeLinesIf` destroys N − K of them. The lambda runs `std::find(m_targets…)` per Line, so O(N·T). Then `applyTo` calls `editLine` once per staged Line, and each call walks the records again.
  - VIDEO-6 named the copy. What is new here:
    - the copy includes the source bytes, so embedded fonts are copied on every move;
    - the trim is O(N·T), which matters for batch drags of 200 Lines;
    - `applyTo` adds T more walks;
    - it runs once per **OS event** (OVERLAY-1), not once per frame.
  - How often: per drag move that changes the staged text. That is every move for Drag, Scale, Rotate, Rectangle clip, Vector clip, Vector drawing, Perspective and All tags.
  - What the user sees: drags slow down as the file grows, even when only one sign changes.
- **Evidence:**
  - **Proves:** the copy, the by-value `SourceText`, the trim lambda and the per-Line `editLine` walk.
  - **Infers:** at 50,000 Lines this is the largest single term per move (see "Which factor dominates").
- **Impact:** high on big scripts, which typesetting projects often are, with fonts attached.
- **Measure:** G + V. Drag Scale on one sign, then Drag with a 200-Line batch, for 5 s each. Use heaptrack for allocations per move and a trace zone on `Gesture::preview`. Repeat with 20 MB of embedded fonts. Not covered.
- **Fix sketch:**
  - Local (part of PERF-3's "direct trimmed previews"): build the preview directly. Copy the non-Event sections, then only the Lines that pass the time test, with the staged text applied while copying. Look targets up in a `std::set` or a flat sorted vector. The source bytes are not needed for a renderer encode, so drop them (an empty `SourceText`, or the shared one from PERF-1).
  - Deeper (PERF-3 step 3): a draft overlay in the `SubtitleFeed`. The tools hand over `(LineId → staged text)` and libass edits those events in the live track. No Document is built at all.
- **Risk:** the renderer bytes must stay identical to `encodeAss(full preview)` for the kept Lines. The current `Gesture::preview` is the oracle. The playing branch of the trim (`timeMs <= start - 5`) must be kept.
- **Rust:** no, for now. It moves with the Document (#1311).

## OVERLAY-3: Gradient and Text on path encode and parse the whole script on every move

- **Where:**
  - `src/ui/visual_tools_controller.cpp:810-828`: `out = staged ? m_gesture->preview(...) : document;`.
  - Callers that preview without a gesture:
    - `GradientTool::pointer` → `refresh` → `toolChanged` (`src/application/visual_gradient.cpp:435-477`), with `previewLines` and `hiddenLines` at `:510-519`;
    - `TextOnPathTool` (`visual_text_on_path.cpp:127-208`, `:410-422`);
    - `VectorClipTool::previewLines` (the mask Line, `visual_clip.cpp:966-980`) whenever no gesture is open.
  - Then `src/app/application.cpp:2289` (`setSubtitles(rendererScript(*preview))`).
- **What happens:**
  - With no gesture, `previewDocument` copies the **whole** Document and does not trim it. Every Line goes to `encodeAss`, and libass parses the whole script into a new track.
  - That is the CORE-2 per-keystroke cost, paid once per pointer move. T2 records about 330–400 ms per keystroke on a 90k-event file (October build).
  - On top of that, per move:
    - Gradient's `targets()` calls `transform::context(host)`, which builds the F-int timebase and decodes all Styles (`visual_gradient.cpp:173-195`);
    - by-character mode measures through `QtTextMeasurePort` with no cache (`:244-251`, FX-9);
    - `previewLines()` returns `m_preview` **by value** twice per `updatePreview`, once for the key and once for the build.
  - What the user sees: with a big script, dragging a gradient handle or a path handle runs at a few frames per second (inferred).
- **Evidence:**
  - **Proves:** the untrimmed branch, the no-gesture drags in both tools, and the per-move `toolChanged` → `updatePreview`.
  - **Infers:** the frame rate, scaled from T2's October number.
  - FX-8 covered the measuring and the U × steps preview Lines of Text on path. It did not cover the whole-script encode and parse.
- **Impact:** high for these two tools. It is the slowest per-move path in the area.
- **Measure:** G + V. Gradient (linear, by-character) on one sign, and Text on path on a 60-character Line, dragging a handle for 5 s. Record `encodeAss` bytes per move, `prepare` time and frame interval p95. Not covered.
- **Fix sketch:** local.
  - `previewDocument` applies the same time trim as `Gesture::preview` in both branches. Factor the trim out of `Gesture` into one function used by both.
  - When `playing` is true, keep today's "lines ahead" rule.
  - Return the preview Lines by `const &`.
  - Deeper: the same `SubtitleFeed.previewChanged(PreviewOverlay{replaced, extra, hidden})` as OVERLAY-2.
- **Risk:**
  - These previews stay up while the user seeks or plays, unlike a gesture. A trimmed preview must be rebuilt when the shown frame leaves the kept window. The `m_previewKey` must then include the window.
  - The oracle is the untrimmed render at the shown time.
- **Rust:** no.

## OVERLAY-4: every move renders libass on the GUI thread, and every present re-runs the whole video fan-out

- **Where:**
  - `src/application/video_session.cpp:202-215` (`setSubtitles` → `render(); present();`), `:357-366` (`render`), `:380-404` (`present`, then `notify()` in `done`).
  - `src/ui/video_presenter.cpp:229-231`, `:253-259` (a superseded present still resolves `done`).
  - The fan-out: VIDEO-2 listeners, `src/ui/visual_tools_controller.cpp:65-77`.
- **What happens:**
  - Each move ends in a synchronous `ass_render_frame` plus blend, O(A), on the GUI thread.
  - Each present's `done` calls `notify()`, so `VideoController::changed` fires for a paused re-present at the same frame. That reaches about 20 C++ listeners and every binding on `VideoController` and `VideoViewController`. It also reaches the tools' frame handler: two `currentWarning()` calls, then `emit changed()` (because `!playing()`), which runs OVERLAY-5's storm one more time.
  - At E > f, the superseded presents still notify. So the fan-out runs E times a second, not f times.
  - What the user sees: drag lag that grows with the sign's size and blur, and with video resolution.
- **Evidence:**
  - **Proves:** the synchronous render, `notify()` in `done` with no outcome check, and the `Superseded` resolve.
  - **Infers:** the share. The render grows with A; the fan-out is fixed per move.
- **Impact:** high at 4K and for heavy signs; medium otherwise.
- **Measure:** small script with one blurred sign (`\blur5`), V at 1080p and a 4K file. Drag Scale for 5 s. Record trace zones `render` and `present`, `VideoController::changed` emits per second (expect about E today), and frame interval p95. Not covered.
- **Fix sketch:**
  - Local:
    - In `present`'s `done`, call `notify()` only for `Accepted` results whose frame or time differs from the last one notified. A same-frame overlay refresh is not a video state change.
    - With OVERLAY-1, render at most once per frame.
  - Deeper (PERF-6, PERF-7):
    - PERF-6 splits the signal, so a subtitle re-present emits neither `stateChanged` nor `positionChanged`;
    - PERF-7 renders the paused overlay on the `PlaybackPipeline` worker, which makes drag renders off-thread too. The worker must drop stale requests (render the newest only).
- **Risk:** some listener may rely on a `changed` after a subtitle refresh. `grep` for listeners that read `lastPresent()` or render state. The PERF-6 split must name this case explicitly.
- **Rust:** no. This is QObject wiring and an adapter over libass.

## OVERLAY-5: one move emits `changed` 3 or 4 times, and each emit rebuilds values, walks the Lines and refreshes the status bar

- **Where:**
  - Emits: `visual_tools_controller.cpp:926` (`pointer`), `:424-430` (`toolChanged`), `:65-77` (the frame handler via OVERLAY-4).
  - Readers:
    - `VisualToolBar.qml:93-98`, `:108-113`, `:140-149`, `:281`, `:439`, `:519`;
    - `VisualPointerReadout.qml:14-19`, `:38`;
    - `VisualOverlay.qml:89-94` (cursor) and `:239` (warning);
    - `VisualLastChange.qml:11`;
    - `VisualHandleTip.qml:27-31`;
    - `status_bar_controller.cpp:56`.
  - Builders: `values()`/`valueMaps` (`:1318-1341`), `targetCount` (`:537-546`) → `BatchPicker::targets` (`visual_tools.cpp:416-427`) → `hasLine` (`edit_session.cpp:15-19`), `currentWarning` (`:1188-1207`).
- **What happens:**
  - `changed` is the NOTIFY of 13 properties. Every binding on any of them re-runs on every emit.
  - Per emit:
    - `values()` is called 2 + V times. Each call is a new `QVariantList` of 10-key maps with 2 `QCoreApplication::translate` lookups per value. QML calls the C++ getter once per binding; there is no shared cache.
    - `targetCount` runs twice. Each is a full `lines()` walk (`hasLine` makes a by-value N-pointer vector).
    - `warning()` runs `currentWarning()`, another walk.
    - The status bar rebuilds its 7 strings.
  - `currentWarning()` runs about 7 times per Scale move (pointer, `overlay()`, 3 labels, 2 in the frame handler) and about 9·T times per Drag move.
  - None of these values change during a drag except the 2 + V value texts. The rest is wasted.
  - How often: c × E per second.
- **Evidence:**
  - **Proves:** the emit sites, the NOTIFY mapping (`visual_tools_controller.h:36-56`), the readers and the walks in the builders.
  - **Infers:** the binding count. About 50 reads by text count, more inside the rail's 14 delegates. Use the QML profiler.
- **Impact:** medium-high. It is about 13 O(N) walks per move on its own, and it is also the hover cost (OVERLAY-6).
- **Measure:** G + V, drag Scale. Count `values()`, `currentWarning()` and `hasLine()` calls per move (temporary counters in a test build) and binding evaluations per second (QML profiler). Not covered.
- **Fix sketch:**
  - Local:
    - `pointer()` emits nothing itself. The tool reports what changed through `toolChanged()`.
    - Split `changed` into `valuesChanged` (values, lastChange), `cursorChanged` (pointerShape, hideCursor), `warningChanged` and `stateChanged` (family, rail, batch, gesture, edit target, escapable). Emit each only when its value differs.
    - Cache `values()` as a `QVariantList` keyed by a tool-state serial, so 2 + V reads cost one build.
    - Cache `currentWarning()` per (session revision, draft serial, active Line, shown frame), using PERF-1's id index.
    - Cache `targetCount` per (revision, selection, picks).
  - Deeper: a **ToolFrame** value (see Design) that the controller computes once per frame and QML reads as one object.
- **Risk:** QML NOTIFY names are internal, not plugin API. Many visual-tool UI tests read these properties, and they keep working when the property names stay. Collides with #1659 (crosshair toolbar QML).
- **Rust:** no.

## OVERLAY-6: hover rebuilds the tool overlay several times per event, and six tools repaint the Canvas on every hover move

- **Where:**
  - `src/ui/VisualHandleTip.qml:14-31`; `src/ui/visual_tools_controller.cpp:1083-1091` (`handleAt` → `t->overlay(*this)`), `:1069-1081` (`handleRows`, the same build again when the toolbar is a column).
  - Unconditional `toolChanged()` on hover: `visual_position.cpp:392`, `visual_crosshair.cpp:119`, `visual_clip.cpp:557`, `:809`, `visual_drawing.cpp:932`, `visual_text_on_path.cpp:206-207`.
- **What happens:**
  - `VisualHandleTip.refresh()` runs on each `HoverHandler.pointChanged`, on each `overlayChanged` and on each `changed`. Each call runs `handleAt`, which runs `currentWarning()` and builds the **whole** overlay to hit-test one point.
  - For the six tools above, each hover event also does: `overlayChanged` → `overlay()` → Canvas repaint at the next frame; `refreshOptions()` (OVERLAY-9); an `updatePreview()` key build; two `changed` storms (OVERLAY-5).
  - For Drag, `overlay()` walks the Lines once per target, so one hover event costs about 5·T walks for overlays plus about 9 for warnings and 4 for `targetCount`.
  - Crosshair, the default tool: `measureLabel` builds a `QFontMetricsF` per move (`:406-412`), and the Canvas repaints its 9-pass outlined label every frame the pointer moves.
  - How often: per hover event (E per second).
  - What the user sees: the pointer feels heavy over the video even with no drag, more so in big scripts with Drag selected.
- **Evidence:**
  - **Proves:** the three triggers, the full overlay build in `handleAt`, and the unconditional `toolChanged` sites.
  - **Infers:** the share against the drag cost.
- **Impact:** medium. Hover is the most frequent state, but it does no libass work and no Document copy.
- **Measure:** G + V. Hover in a circle for 5 s with Crosshair, Drag and Scale. Record GUI-thread CPU per event, `overlay()` builds per event and frame interval p95. Not covered.
- **Fix sketch:** local.
  - Keep the last `Overlay` built for the current tool-state serial in the controller, and hit-test that in `handleAt` and `handleRows`.
  - `VisualHandleTip` listens to pointer moves only, and only when no gesture is open.
  - In the six tools, call `toolChanged()` on hover only when something drawn changed: the hovered handle, the cursor shape, or the crosshair position. The crosshair still changes on every move, but OVERLAY-1 makes that once per frame.
- **Risk:** hover highlights must still appear. The tests in `visual_tools_workflow.cpp` check the handle tip by objectName.
- **Rust:** no.

## OVERLAY-7: the overlay is a JS Canvas marshalled through `QVariantMap`s on every `overlayChanged`

This finding extends VIDEO-3 to drag and hover. It adds no new mechanism.

- **Where:** `src/ui/VisualOverlay.qml:164-234`, `src/ui/visual_tools_controller.cpp:1267-1316`.
- **What happens:**
  - VIDEO-3 covered the per-played-frame repaint. During a drag or hover, the `shapes` binding re-runs `overlay()` and builds the `QVariantList` on **every** `overlayChanged`: 1 or 2 per move, so E or 2E per second.
  - The paint itself is coalesced to one per frame by `requestPaint`. It clears P pixels and redraws everything.
  - The cost grows with the panel, not the video. In fullscreen on a 4K screen, P is 8.3 Mpixel.
- **Evidence:**
  - **Proves:** the binding and the marshalling per emit.
  - **Infers:** that the Image render target uploads the whole canvas each paint (Qt `Canvas` default `renderTarget: Canvas.Image`).
- **Impact:** medium; high in fullscreen on 4K displays.
- **Measure:** fullscreen on a 4K display, hover with Crosshair and drag Scale for 5 s. Record `Canvas::paint` time, texture upload bytes per frame and frame interval p95.
- **Fix sketch:** as in VIDEO-3 and PERF-6 (Q1061): a C++ `VisualOverlayItem::setOverlay(const visual::Overlay &)` with a `QSGNode` tree. Until it lands, OVERLAY-1 plus "emit only when shapes differ" cuts the marshalling to one per frame.
- **Risk:** as in VIDEO-3: pixel differences, and UI tests on `visualCanvas`.
- **Rust:** no.

## OVERLAY-8: tool steps rebuild their context, and All tags drops its outline cache while dragging

- **Where:**
  - `transform::context` (`visual_transform.cpp:639-667`), called on each drag step by Scale (`visual_scale.cpp:250`), Rotation Z and XY (`visual_rotation.cpp:260`, `:786`), All tags (`visual_all_tags.cpp:911`), Position shifter (`visual_shift.cpp:239`) and Gradient (`visual_gradient.cpp:179`).
  - `AllTagsTool::overlay` (`visual_all_tags.cpp:1734-1832`): `fresh` requires `!gesture` (`:1754-1757`).
- **What happens:**
  - `context()` per step costs O(F + S + R) (VIDEO-6, already in PERF-3's `ToolContext`).
  - **New:** All tags caches its target outlines, but the cache is skipped whenever a gesture is open. So during a drag, every `overlay()` call does the following:
    - rebuilds `context()`;
    - walks all Lines;
    - for up to 64 targets, runs `lineBox` (text measuring through `QtTextMeasurePort`, uncached, FX-9) and `measureLabel` (a new `QFontMetricsF`).
  - That happens once per `overlayChanged`, so once or more per move.
- **Evidence:**
  - **Proves:** the `!gesture` condition and the per-call measuring.
  - **Infers:** the cost of measuring. FX-9 shows each measure builds a `QImage`, a `QFont`, a `QFontInfo` and a `QFontMetrics`.
- **Impact:** medium. High for All tags with a batch.
- **Measure:** G + V. All tags with 64 picked Lines, drag a value for 5 s. Count `QtTextMeasurePort::measure` calls per move.
- **Fix sketch:**
  - Local: during a gesture, measure only the targets whose staged text changed since the last build. The others keep their outline from the cache. The cache key gets the gesture's `stagedKey()` hash instead of "no gesture".
  - Deeper: the `ToolContext` from PERF-3, plus a measure cache keyed by (font, size, bold, italic, text) (FX-9).
- **Risk:** the outline numbers must stay the same. `visual_all_tags_tests.cpp` pins them.
- **Rust:** no.

## OVERLAY-9: every `toolChanged` rebuilds and deep-compares the option list and the preview key

- **Where:** `src/ui/visual_tools_controller.cpp:424-430`, `:694-748` (`refreshOptions`, `optionMaps`), `:837-861` (`updatePreview` key).
- **What happens:**
  - On each `toolChanged()` (1 or 2 per move, also on hover for six tools):
    - `refreshOptions()` asks the tool for its options and builds a 16-key `QVariantMap` per option, with nested `QStringList`s and `translate` calls. Then it deep-compares the whole list with the last one.
    - `updatePreview()` concatenates the staged text, every preview Line's text and every hidden id into a key string, and compares it.
  - The options don't change during a drag. The key exists only to skip work, but it costs O(preview bytes) to build.
  - For Text on path with slide on, that is U × steps Lines per move (FX-8).
- **Evidence:** **proves** both rebuilds per `toolChanged`.
- **Impact:** low-medium; it grows with the option count and the preview size.
- **Measure:** count `optionMaps` builds per move; time `updatePreview` with Text on path slide over 120 frames.
- **Fix sketch:** local.
  - Tools report `optionsChanged` themselves, or the controller compares a cheap option serial.
  - The preview key becomes a counter the tool bumps when its preview changes, plus `Gesture`'s own staging serial.
- **Risk:** a missed bump leaves a stale preview. Keep the old key as a debug assert in tests.
- **Rust:** no.

## OVERLAY-10: release commits once, then re-encodes and re-parses the whole script

- **Where:**
  - `src/ui/visual_tools_controller.cpp:354-371` (`commitGesture` → `m_edited`).
  - `src/app/application.cpp:2281-2284` (`reloadFromSession(); refreshViews();`), `:2290` (`videoScript.clear()`), `:2952-2998` (`showVideoSubtitles`).
- **What happens:**
  - The drag never writes the Document. Release writes it once through `EditSession::run`. Then:
    - the CORE-1 snapshot and the PERF-4 fan-out run;
    - `showVideoSubtitles` re-encodes and re-parses the **whole** script, because the preview cleared `videoScript`.
  - That is one CORE-2-sized stall per drag, at the moment the user lets go.
- **Evidence:**
  - **Proves:** the chain.
  - **Infers:** the stall size on G (T2's October number).
- **Impact:** medium; it is felt as a hitch at the end of each drag.
- **Measure:** G + V. Time from release → idle.
- **Fix sketch:** covered by PERF-1 (snapshot), PERF-3 step 2 and step 3 (revision key, incremental feed) and PERF-4 (commit fan-out). With the `SubtitleFeed`, the commit replaces T events in the live track.
- **Risk:** as in those cards.
- **Rust:** no.

## OVERLAY-11: each preview recomputes the font leases

- **Where:** `src/app/application.cpp:2288` → `setVideoFonts` (`:3058-3085`) → `subtitleFonts` (`:3040-3049`) → `attachedFontLeases` → `core::attachedFontsKey` (`ass_attachments.cpp:206-217`).
- **What happens:**
  - Per preview (per move), it walks every section and every font record to rebuild the key. It copies three lease vectors and compares them with the last ones.
  - The comparison almost always says "same".
- **Evidence:** **proves** the walk and the copies per call.
- **Impact:** low. The walk is O(font records), not O(font bytes).
- **Measure:** G with 20 MB of embedded fonts; trace zone on `setVideoFonts` during a drag.
- **Fix sketch:** local. Skip it when `(document generation, project fonts serial, catalog serial)` hasn't changed. #1660 (MKV fonts) touches the same function; land after it.
- **Risk:** #1660.
- **Rust:** no.

---

## Ranking by share of the per-move cost

Inferred from the formulas. PERF-0 must confirm it.

1. **OVERLAY-1** (no coalescing). It multiplies everything by about E / f, and on Wayland it causes the backlog.
2. **OVERLAY-2** (full Document copy and trim per move). The largest term on big scripts, for every gesture tool.
3. **OVERLAY-3** (whole-script encode and parse for Gradient and Text on path). The largest term of all for those two tools.
4. **OVERLAY-4** (GUI-thread libass render per move, and the fan-out after each present). The largest term on small scripts at 4K.
5. **OVERLAY-5** (`changed` storm: about 13 O(N) walks per move, plus values marshalling).
6. **OVERLAY-6** (hover).
7. **OVERLAY-7** (Canvas). Large in fullscreen on 4K displays.
8. **OVERLAY-8** (context and All tags outlines).
9. **OVERLAY-9** (options and preview key).
10. **OVERLAY-10** (release hitch).
11. **OVERLAY-11** (font leases).

## Proposed fix order

The target shape: the pointer drives a draft overlay only, libass gets a one-Line draft render, the Document is written once on release, and events are coalesced to the frame clock.

1. **Coalesce to the frame** (OVERLAY-1). It is small, local, and divides every other cost by about E / f. It is new and goes first.
2. **One trim for every preview, built directly** (OVERLAY-2 local, OVERLAY-3). Copy only the header and the kept Lines, with no source bytes. This is PERF-3's "direct trimmed previews", extended to the no-gesture tools.
3. **Stop the emit storm** (OVERLAY-5, OVERLAY-6, OVERLAY-9):
   - split `changed`;
   - cache `values()`, `currentWarning()`, `targetCount` and the last `Overlay`;
   - no `toolChanged` on hover when nothing drawn changed.
4. **No fan-out for same-frame re-presents** (OVERLAY-4 local), together with PERF-6's signal split.
5. **A draft overlay in the `SubtitleFeed`** (PERF-3 step 3). The tools hand over staged events, so there is no Document and no parse per frame. This is "libass gets a one-Line draft render".
6. **Render on the worker, newest-only** (PERF-7's paused render, applied to drag renders too).
7. **Scene-graph overlay item** (PERF-6, Q1061) and the **ToolContext** (PERF-3), plus the All tags gesture cache (OVERLAY-8).
8. The release hitch goes away with PERF-1, PERF-3 step 3 and PERF-4 (OVERLAY-10).

## What PERF-3, PERF-6 and PERF-7 already cover, and what is new

**Already covered:**

- **PERF-3** (#1678):
  - the `ToolContext` (OVERLAY-8's `context()` part);
  - direct trimmed previews for `Gesture::preview` (OVERLAY-2 local);
  - the `SubtitleFeed` (OVERLAY-2 deep, OVERLAY-10);
  - skipping unchanged overlay uploads;
  - the "pointer → frame p95 while dragging Scale" metric.
- **PERF-6** (#1681):
  - the `VideoController` split, which helps OVERLAY-4 only if same-frame re-presents emit neither signal;
  - "emit `overlayChanged` only when shapes change" (for the frame handler);
  - a cached warning (for the frame handler);
  - the scene-graph overlay item (OVERLAY-7).
- **PERF-7** (#1682):
  - the paused overlay rendered on the worker (OVERLAY-4 deep);
  - screen-size overlays (VIDEO-8).

**New:**

1. **Pointer coalescing to the frame clock** (OVERLAY-1). No card has it. It is the biggest lever.
2. **No-gesture previews are untrimmed** (OVERLAY-3). Gradient and Text on path encode and parse the whole script per move. PERF-3's "direct trimmed previews" names only the gesture path.
3. **The trim's hidden costs** (OVERLAY-2): the source bytes, embedded fonts included, are copied per move; the trim is O(N·T); `applyTo` walks T more times.
4. **The drag triggers the video fan-out through the present callback**, superseded presents included (OVERLAY-4). PERF-6 must name this case.
5. **The `changed` storm per move and per hover** (OVERLAY-5): 3 or 4 emits, (2 + V) `values()` builds each, `targetCount` as two O(N) walks, about 7 `currentWarning()` walks. PERF-6 only treats the frame handler.
6. **Hover** (OVERLAY-6): `VisualHandleTip` rebuilds the whole overlay 2 to 4 times per event, and six tools repaint and rebuild options on every hover move.
7. **`refreshOptions` and the preview key per `toolChanged`** (OVERLAY-9).
8. **All tags drops its outline cache during a gesture** and measures up to 64 Lines per overlay build (OVERLAY-8).
9. **`setVideoFonts` per preview** (OVERLAY-11).

Suggested card placement: items 1, 5, 6 and 7 go into PERF-6 (a "visual tools controller" step). Items 2, 3 and 8 go into PERF-3's preview step. Item 4 is one line in PERF-6's split, with the PERF-7 worker render. Item 9 goes with #1660 and PERF-3.

## Harness scenario (for PERF-0)

- **Fixtures:**
  - **G + V:** the pinned 50,000-row generator, plus V (ten-minute 1080p H.264).
  - **Small + V:** a 200-Line real typesetting script (for example `tests/fixtures/import/srv3/golden/sample2.ass`, or a pinned sign script).
  - **Small + 4K:** the same small script on the reported 4K stress file.
  - **G + fonts:** G with 20 MB of embedded fonts, for OVERLAY-2 and OVERLAY-11.
  - **The sign:** add one sign Line visible at frame 1,000: `{\an5\pos(960,540)\fs72\bord4\blur3\fscx100\fscy100}Overlay drag probe`. Pause on frame 1,000 and make it the active Line.
- **Viewport:** the contract's 1536×768 at 100%, then 150%. Also fullscreen on a 4K display for OVERLAY-7.
- **Input:** inject moves asynchronously, as real devices do, so the queue can back up. `QTest::mouseMove` is synchronous and would hide the backlog.
  - Use `QWindowSystemInterface::handleMouseEvent<QWindowSystemInterface::AsynchronousDelivery>` from a 1 ms `QTimer` with real timestamps.
  - Runs at **1,000 Hz** and **125 Hz**.
  - **Drag path:** press on the tool's handle, then move along a circle of radius 150 logical px around the handle for 2 s (about 2,000 or 250 events), then release.
  - **Hover path:** the same circle with no button.
- **Tools:**
  - Scale (the arrow handle), Drag (the cross), Rotate Z (the ring);
  - Rectangle clip (a corner), Vector clip (a point), Vector drawing (a point);
  - Perspective (an inner corner), Gradient (linear, the end handle), Text on path (a path point, slide off);
  - All tags (a value drag), and Crosshair (hover only).
  - Each tool once with T = 1, and Drag and Scale again with a 200-Line batch.
- **Metrics:**
  - **Primary:** presented-frame interval **p95** (and p99) during the drag, from `frame_swapped`. Contract style, five runs, nearest-rank.
  - **Second:** pointer → presented-position latency p95. Probe `pointer_in` (event timestamp) and tag each overlay render with the newest event id it used. Latency ends at the frame that shows it.
  - **Diagnostics per move:** GUI-thread time split into zones (`pointer`, tool step, `updatePreview`/`Gesture::preview`, `encodeAss`, `prepare`, `render`, `present`, `changed` emits); moves handled per presented frame; queue delay; counts of Document copies, `lines()` calls, `currentWarning()`, `overlay()` and `values()` builds; `setSubtitles` per second; `overlayUploads` per second; `VideoController::changed` emits per second; QML binding evaluations per second (QML profiler); and heaptrack allocations per move.
- **Coverage today:** none. `tests/perf` has no visual-tool or pointer workload. The UI tests (`tests/ui/visual_*_workflow.cpp`) drive the same items by objectName (`visualPointer`, `visualCanvas`) and are a good base for the injector.

## Design: the shallow modules and the deeper ones

1. **`VisualToolsController` is shallow toward QML.**
   - Its interface is 25 properties on 3 coarse signals, and every getter rebuilds its value. Each binding pays for its own build, and the cost spreads over about 50 readers.
   - **Proposal:** a deeper **ToolFrame** module. The interface: `pointer(event)` only records; `frame()` returns one immutable value per display frame: `{overlay, values, warning, cursor, handleRows, serial}`.
   - QML binds `tools.frame.*` and gets one `frameChanged` per frame at most.
   - Behind the seam: coalescing (OVERLAY-1), the caches (OVERLAY-5, OVERLAY-6, OVERLAY-9) and the hit test on the cached overlay.
   - Leverage: one place for every per-move fix. Locality: the tools keep their `VisualTool` interface.
2. **Previews are Documents.**
   - Every tool's preview becomes a whole `core::Document`, then bytes, then a libass track. The cost of "show one changed sign" is the cost of the file.
   - **Proposal:** tools describe a preview as `PreviewOverlay{replaced: LineId → text, extra: LineRecords, hidden: LineIds}`. `SubtitleFeed.previewChanged(PreviewOverlay)` (PERF-3's interface) applies it to the live track.
   - The seam is `VisualToolsController::updatePreview` → `m_preview`. Today it passes `const core::Document *`; it would pass the `PreviewOverlay`.
   - `Gesture::preview`, `previewDocument` and the `setPreview` lambda collapse into it. OVERLAY-2, OVERLAY-3 and OVERLAY-10 land in one module.
3. **The render after a preview is coupled to the video fan-out.** `present()`'s `done` → `notify()` treats a subtitle refresh as a video state change. PERF-6's split is the seam; the presenter result just needs to carry "same frame".

## Area map

| Module | Files | Read |
| --- | --- | --- |
| Overlay QML | `VisualOverlay.qml`, `VisualHandleTip.qml`, `VisualToolBar.qml` (bindings part), `VisualPointerReadout.qml`, `VisualLastChange.qml` (head), `Main.qml:6470-6592`, `:6712-6722` | 5 files + 2 ranges |
| Controllers | `visual_tools_controller.{h,cpp}`, `video_view_controller.cpp` (`pointer`), `status_bar_controller.cpp`, `video_controller.cpp` (`sessionChanged`), `audio_controller.cpp` (`setVideoFrame`) | 6 files |
| Tool host and gesture | `visual_tools.cpp` (`Gesture`, `BatchPicker`), `visual_transform.cpp` (`context`, `findLine`), `edit_session.cpp` (`hasLine`) | 3 files |
| Tools (pointer, overlay, values, warning, preview) | `visual_position.cpp`, `visual_scale.cpp`, `visual_rotation.cpp`, `visual_clip.cpp`, `visual_drawing.cpp`, `visual_perspective.cpp`, `visual_gradient.cpp`, `visual_text_on_path.cpp`, `visual_crosshair.cpp`, `visual_all_tags.cpp`, `visual_shift.cpp` | 11 of 17 tool files |
| Preview → libass → screen | `application.cpp` (`setPreview` lambda, `showVideoSubtitles`, `setVideoFonts`, `subtitleFonts`, `followVideoInAudio`, the `wireMedia` listeners), `application_translation.cpp` (`rendererScript`), `video_session.cpp` (`setSubtitles`, `render`, `present`, `notify`), `subtitle_render.{h,cpp}`, `libass_renderer.cpp` (`prepare`, `draw`), `video_presenter.cpp` (`present`, `updatePaintNode`, `updateScreenSize`) | 7 files |
| Core | `document.h` (`SourceText`, `LineRecord`), `ass_load.cpp` (`lines`, `editLine`, `removeLinesIf`), `ass_attachments.cpp` (`attachedFontsKey`) | 3 files |
| Qt | `qquickdeliveryagent.cpp`, `qguiapplication.cpp` (a Qt 6 copy in `~/.cache/w8-1109/qt`) | 2 files |

**Skimmed only:**
- `visual_script.cpp` (`scriptState`), `visual_vector.cpp` and `shape_editor` (the freehand editor; its per-sample stage cost is not traced);
- `visual_view.cpp`;
- `visual_all_tags.cpp` outside `overlay` and `pointer`;
- `visual_perspective.cpp` outside `follow`, `stageAll` and the drag branch;
- `VisualToolRail.qml` and `VisualValueField.qml` (only counted their bindings);
- the X11, Windows and Wayland platform plugins (compression claims are inferred from Qt docs, not read).

## Top 5

1. **OVERLAY-1:** pointer moves are never coalesced. Every OS event at up to 1,000 Hz runs the whole chain, libass included. On Wayland the queue backs up and the handle trails the pointer.
2. **OVERLAY-2:** each drag move copies the whole Document, source bytes and embedded fonts included, then trims it in O(N·T).
3. **OVERLAY-3:** Gradient and Text on path skip the trim, so each move encodes and parses the whole script (CORE-2's cost per pointer move).
4. **OVERLAY-4:** each move renders libass on the GUI thread, and each present, superseded or not, re-runs the full `VideoController::changed` fan-out.
5. **OVERLAY-5:** one move emits `changed` 3 or 4 times. Each emit rebuilds `values()` 2 + V times, walks every Line about 3 times and refreshes the status bar.

## Rust verdict for the area

No for this area now. The costs are in the wiring: uncoalesced events, a preview built as a whole Document, a coarse signal and getters that rebuild on every read. A Rust tool layer behind the same `VisualHost` and `Document` seams would pay the same copies, and a cxx crossing per move would add marshalling.

The visual tools stay "later", moving with the Document (#1311 Track A step 6), as in the VIDEO verdict. Do it after the ToolFrame and `PreviewOverlay` seams exist. Then the Rust side gets `&ToolContext` in and a `PreviewOverlay` plus an `Overlay` out: plain data, byte-checkable against today's `stagedKey()` and `overlay()` output.
