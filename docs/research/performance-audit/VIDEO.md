# VIDEO: performance and memory findings

Area: the video and subtitle-render pipeline, from the provider to the pixels on screen. Source: origin/main at c0a3032e0. All paths below are relative to that tree.

Words used: W and H are the video's width and height in pixels. N is the number of lines in the Document. F is the number of video frames. K is the number of keyframes. T is the number of lines a visual tool targets. "Frame bytes" means W×H×4 (BGRA): 8,294,400 bytes at 1920×1080 and 33,177,600 bytes at 3840×2160.

Contract numbers come from `docs/performance.md`: "E keystroke → visible" 50 ms, "V seeded random seek → correct frame" 500 ms warm / 1,500 ms cold, and the G (50,000-row) and V (ten-minute 1080p H.264) fixtures.

---

## VIDEO-1: each edit re-encodes the whole Document and libass re-parses the whole script, on the GUI thread

**Where**
- `src/app/application.cpp:2153-2158` (editor `changed` → `m_editRefresh->start()`, a 0 ms single shot).
- `src/app/application.cpp:3103-3117` (`refreshVideo` → `showVideoSubtitles`).
- `src/app/application.cpp:2952-2998` (`showVideoSubtitles`).
- `src/ui/line_editor_controller.cpp:2753-2777` (`draftDocument`).
- `src/ui/visual_tools_controller.cpp:830-835` (`subtitles`).
- `src/app/application_translation.cpp:40-43` (`rendererScript` = `encodeAss`).
- `src/application/video_session.cpp:202-215` (`setSubtitles`).
- `src/backends/libass_renderer.cpp:201-262` (`prepare` → `ass_read_memory`).

**What happens**
- Each editor change starts `m_editRefresh`. On the next event-loop pass `refreshVideo` calls `showVideoSubtitles`.
- With live editing on and a video loaded, it builds `draft = editor().draftDocument()`. That function does `core::Document document = s->document();`, a full Document copy, and then patches one line.
- `visualTools().subtitles(...)` may copy the Document again: `out = staged ? ... : document` when a tool has preview lines or hidden lines.
- `rendererScript(d)` encodes the whole Document to ASS bytes.
- `if (script != activeMedia().videoScript)` compares every byte. Then `activeMedia().videoScript = script` copies every byte.
- `setSubtitles` → `m_renderer.prepare(...)`. That hashes the whole script (`scriptHash`) and, unless an identical script is already cached, runs `ass_read_memory` over all of it. Then `render()` + `present()` draws the shown frame again.
- All of this runs on the GUI thread, once per keystroke (the 0 ms timer only merges events that land in the same pass).
- The same path runs from `refreshViews()` (`application.cpp:2862`) after every committed command. The branch `session->revision() != activeMedia().videoRevision` has **no** `hasVideo()` guard. So a user with **no video open** still pays a full encode plus a libass parse on every commit. Only the `draft` branch checks `hasVideo()`.
- `setVideoFonts(target)` also runs on each pass and rebuilds the font lease list (`subtitleFonts` → `attachedFontLeases` → `attachedFontsKey`, which walks every `[Fonts]` line).
- The fork's `LIBASS_HAS_TRACK_EVENTS_MODIFIED` is required at compile time (`libass_renderer.cpp:11`) but no call site uses it. Every change is a whole-track parse.

**Evidence**
- Proved: the call chain above, the full copy in `draftDocument`, the missing `hasVideo` guard on the revision branch, and a full `ass_read_memory` per new script.
- Inferred: cost grows linearly with script size. With the 50,000-row G fixture this is likely the largest per-keystroke cost in the app. The earlier audit already flagged the re-encode (`rust-migration-audit.md:99`).

**Impact:** high. It runs on every keystroke and every commit for every user, with or without video, and it grows with N.

**Measure**
- Open G (50,000 rows) with V loaded. Type 100 characters into one line. Record keystroke → presented frame p95 (the contract's E metric, gate 50 ms), plus a Tracy or perf trace split into `draftDocument`, `encodeAss`, `prepare` and `render`.
- Repeat with no video and record the commit → idle time.
- No benchmark covers this. `tests/perf/subtitle_perf.cpp` times `renderScaled` only, never `prepare`. Add `subtitles.prepare.G` and `app.keystroke.liveVideo`.

**Fix sketch**
1. Local fix: skip the whole branch when `!activeMedia().video->hasVideo()`, and mark the renderer stale so the next video open encodes once. Small and safe.
2. Local fix: stop copying the Document for the draft. Encode the Document once per revision and cache the bytes, then splice the one draft line's encoded `Dialogue:` row into those bytes. The encoder keeps every other record's source bytes, so the line boundaries are known.
3. Deeper module: a **SubtitleFeed** module between `EditSession` and `SubtitleRendererPort`. Its interface: `documentChanged(revision, changedLineIds)`, `draftChanged(line)`, `previewChanged(PreviewOverlay)`. Behind the seam it keeps one `ASS_Track` and edits events in place through the fork's events-modified hook, falling back to a full parse when styles or Script Info change. That gives leverage: the draft, visual-tool preview, template, node-effect, layer and interpolation previews (`showVideoSubtitles` has six branches) all become one call. It also gives locality: today every preview builds and encodes its own whole Document.

**Risk**
- Rendering must stay byte-identical. The libass image tests (`tests/backends/libass_renderer_tests.cpp`) are the oracle.
- An incremental track must match a full parse exactly (event order, ReadOrder, layer). A test can compare `ass_render_frame` output for both paths.
- Collides with #1660 (MKV fonts on video open: it changes the font lease path that `setVideoFonts` uses) and #1623/#1626 (node-editor video previews feed `showVideoSubtitles`). No Lua or API change.

**Rust:** later. The cost is the design (whole-document copy and parse), not the language. The ASS writer moving to Rust (#1311 Track A step 3) must keep the cached-bytes splice possible.

---

## VIDEO-2: each played frame fans out to about 20 C++ listeners and the whole QML video surface

**Where**
- `src/application/video_session.cpp:592-614` (`showGeneral` → `notify()` per frame).
- `src/ui/video_controller.cpp:72-101` (`sessionChanged` → `emit changed()`).
- `src/ui/video_controller.h:29-50`: `hasVideo`, `frameCount`, `playing`, `looping`, `indexing`, `loaded`, `dummy`, `streamCount`, `chapterCount` and others all `NOTIFY changed`.
- Listeners: `src/app/application.cpp:1612-1671, 1705, 2359, 2372, 2409, 2435`; `src/app/application_video.cpp:41`; `src/app/application_video_timing.cpp:161`; `src/app/application_tabs.cpp:406`; `src/ui/visual_tools_controller.cpp:65`; `src/ui/video_view_controller.cpp:41`; `src/ui/video_fullscreen_controller.cpp:54`.

**What happens**
- During playback every delivered frame calls `notify()`, so `VideoController::changed` fires once per frame (24 to 60 times a second).
- `rg` finds 20 `connect`s to it. Most have a cheap guard. Several allocate per frame: `QString::fromStdString(video.path())` in `application_video.cpp:47`, `application_tabs.cpp:412` and `followVideoInAudio` (`application.cpp:1942`), plus `media.audioKeyframes != video.keyframes()`, an O(K) compare (`application.cpp:1969-1970`).
- `VideoViewController` re-emits `changed` (`video_view_controller.cpp:41`), and 15 of its properties `NOTIFY changed`. Every QML binding on any of those properties is re-evaluated on every frame.
- Per-frame costs that grow with the data are split out below (VIDEO-3, VIDEO-4, VIDEO-5).

**Evidence**
- Proved: one coarse signal for open/close state and for per-frame time, and the listener list.
- Inferred: the binding re-evaluation cost depends on how many QML items bind those properties. Not measured.

**Impact:** high. It is the multiplier behind VIDEO-3 to VIDEO-5, and it runs at the playback frame rate.

**Measure:** play V for 60 s at 1080p. Record the GUI-thread CPU time per frame (perf or Tracy zone in `VideoController::sessionChanged`), dropped presentations (`PlaybackPipeline::Counters::replacedResults`), and QML binding evaluations (`QT_LOGGING_RULES=qt.qml.binding*`, or the QML profiler). Nothing in `tests/perf` covers playback.

**Fix sketch:** deeper module change in `VideoController`. Split the one signal into `stateChanged` (open, close, ready, playing, frame count, streams, chapters) and `positionChanged` (time and frame). Move every per-frame property (`frame`, `timeMs`, `timecode`, `keyframeShown`) to `positionChanged`. Most of them already live on `textsChanged`, which is timer-batched during playback (`video_controller.cpp:103-111`), so the seam is half there. Listeners that only care about state move to `stateChanged`. That puts the per-frame fan-out in one place.

**Risk:** QML property NOTIFY names are internal, not plugin API, but many QML files bind them. Behaviour stays the same if each property moves to the signal that matches when it really changes. #1659 (crosshair toolbar) touches the same QML.

**Rust:** no. This is QObject wiring (#1311 Track B).

---

## VIDEO-3: on each played frame the visual tools scan every line, rebuild the overlay and repaint a JS Canvas

**Where**
- `src/ui/visual_tools_controller.cpp:65-77` (`VideoController::changed` handler).
- `src/ui/visual_tools_controller.cpp:1188-1206` (`currentWarning`).
- `src/ui/visual_tools_controller.cpp:1267-1316` (`overlay()` → `QVariantList` of `QVariantMap`s).
- `src/ui/VisualOverlay.qml:164-232` (`Canvas`, `onShapesChanged: requestPaint()`).
- `src/application/visual_position.cpp:679-718` (`PositionTool::overlay`), `:720-740` (`warning`).

**What happens**
- Per frame the handler calls `currentWarning()` (via `t->warnsOutsideLine() && currentWarning()`) and `warning()`, which calls it again. `currentWarning` does `for (const auto *line : s->document().lines()) if (line->id == *active)`. `Document::lines()` returns `std::vector<const LineRecord *>` **by value** (`src/core/include/hikari/core/document.h:201`). So that is two vector allocations of N pointers plus two linear scans per frame. It does not stop at the first match.
- `videoTimeMs()` changes every frame, so the handler emits `overlayChanged()` on every frame even when no shape moved.
- `overlay()` calls the tool's `overlay(host)` and wraps each shape in a `QVariantMap` with `QStringLiteral` keys. Points become nested `QVariantList`s.
- In QML, `property var shapes: overlayItem.tools.overlay` changes and the Canvas repaints. `ctx.reset()` clears the whole item, then the JS loop redraws every shape. An outlined label costs 9 `fillText` calls (`VisualOverlay.qml:216-222`).
- Canvas uses its default `renderTarget` (Image) and `renderStrategy` (Immediate), so painting runs in QPainter on the GUI thread and the image goes to a texture after each paint.
- `PositionTool::overlay` loops `for (const Data &pos : m_data)` and inside it `for (const auto *l : session->document().lines())`. That is one N-pointer vector per target, so T×N work and T allocations per call, and it does not break on a match. `PositionTool::warning` does the same.

**Evidence**
- Proved: the call chain, the by-value `lines()`, the per-frame `overlayChanged`, and the full Canvas repaint.
- Inferred: with a batch of T targets in a large script, T×N per frame dominates. With T=1 the Canvas repaint and the `QVariant` marshalling likely dominate. Not measured.

**Impact:** high while playing with a visual tool selected (Position is a common default). Medium otherwise.

**Measure**
- Load G and V, choose the Position tool, select 1 line and then 200 lines (batch). Play 30 s.
- Record GUI-thread time in the `VideoController::changed` handler and in `Canvas::paint`, plus presented-frame interval p95 (contract: G scroll 20 ms; no playback gate exists).
- Not covered in `tests/perf`.

**Fix sketch**
- Local fixes:
  - Emit `overlayChanged` from the frame handler only when the tool says the time matters (a tool with `\move`, `\t` or a line that starts or ends between the old and new time). Otherwise compare the new `Overlay` value with the last one and skip on equality.
  - Look the active line up once through an id index (see VIDEO-12) and cache `currentWarning` per (revision, draft serial, frame).
- Deeper module: replace the JS Canvas with a C++ `QQuickItem` that owns a `QSGNode` tree: one geometry node for lines, one for filled polygons, glyph nodes for labels. It takes the `Overlay` struct directly through a seam (`VisualOverlayItem::setOverlay(const visual::Overlay&)`). That removes the `QVariantMap` marshalling and the JS loop, and it lets the scene graph update only changed geometry. The interface stays small: one setter and the colours.

**Risk:**
- Pixel output of the overlay changes slightly (antialiasing, text rendering). There are UI tests on `visualCanvas` by objectName (`tests/ui/visual_*_workflow.cpp`) that must move to the new item.
- Collides with #1659 (crosshair toolbar button removal), but only in the same files.

**Rust:** no for the item (Qt Quick, Track B). Later for the tools themselves (see VIDEO-9).

---

## VIDEO-4: `legacyTimebase()` builds a vector the length of the video on each call, and one caller runs it every frame

**Where**
- `src/application/video_session.cpp:711-726` (`legacyTimebase`).
- `src/app/application.cpp:2429-2435`: the node-effects `setVideoFps` lambda calls `video.legacyTimebase().frameDuration()`. It is wired to `VideoController::changed` through `NodeEffectsController::videoFpsChanged` with no `shown()` guard.
- `src/ui/visual_tools_controller.cpp:864-867` (`timebase()`), used by `visual_transform.cpp:646` `context()` and `visual_script.cpp:433` `scriptState()`.
- Other callers, one per command: `application.cpp:1645, 1974, 2056, 4863, 4914, 5146, 6921, 7406`; `application_video_timing.cpp:180, 206, 270, 344`; `application_formats.cpp:167-168` (twice in one expression); `application_export.cpp:468`.

**What happens**
- `legacyTimebase()` does `timecodes.reserve(m_starts.size()); for (...) timecodes.push_back(...)` and constructs a `LegacyTimebase` from it. That is F ints allocated and filled on each call.
- `NodeEffectsController::videoFpsChanged` runs on every `VideoController::changed`, so during playback once per frame. It only needs one float.
- Visual tools build it again on each `context()` / `scriptState()` (VIDEO-6).

**Evidence**
- Proved: the per-call build and the per-frame caller.
- Arithmetic: F × 4 bytes per call. A 24-minute episode at 23.976 fps has about 34,500 frames (about 138 KB). A two-hour film has about 172,600 (about 690 KB). Timings are not measured.

**Impact:** medium. It is allocation churn at the frame rate for long videos, and it adds O(F) to several commands.

**Measure:** heaptrack while playing V and a two-hour fixture for 60 s. Count allocations from `VideoSession::legacyTimebase` per second. Not covered in `tests/perf`.

**Fix sketch:** local. `VideoSession` builds the `LegacyTimebase` once in `applyFrameTimes()` and hands out `const LegacyTimebase &` (or a `shared_ptr<const>`). It already rebuilds `m_timeline` at the same moment. `frameDuration()` then becomes a field read. This is a deepening of `VideoSession`: one cached value replaces about 25 call sites that each pay for a rebuild.

**Risk:** callers that keep a copy across a frame-times change must still get a copy. The serial `frameTimesSerial()` already exists for that. No API change.

**Rust:** later, with Timing (#1311 Track A step 3).

---

## VIDEO-5: fullscreen rebuilds every keyframe tick item on every played frame

**Where:** `src/ui/VideoFullscreen.qml:448-470`, `src/ui/video_fullscreen_controller.cpp:93-97`, `src/ui/video_controller.h:32`.

**What happens**
- The ticks bar has `Connections { target: fs.shell.video; function onFrameCountChanged() { ticks.refresh() } }`.
- `frameCount` is declared `NOTIFY changed`, so `frameCountChanged` is `changed`, which fires every frame (VIDEO-2).
- `refresh()` calls `keyframeTicks(width)`, which walks all K keyframes and returns a new `QList<int>`. Assigning a new array to `positions` makes the `Repeater` destroy and re-create every tick `Rectangle`.

**Evidence**
- Proved: the signal identity and the per-frame `refresh()`.
- Inferred: the item count is at most min(K, width in pixels). Creating some hundreds of `Rectangle`s per frame is a visible cost in QML.

**Impact:** medium-high in fullscreen playback, zero elsewhere.

**Measure:** fullscreen V playback for 30 s. QML profiler: item creations per second and frame interval p95. Not covered.

**Fix sketch:** local. Refresh only on a real frame-count change (keep the last value in QML or move `frameCount` to the `stateChanged` signal from VIDEO-2). Better still, draw the ticks in one `QQuickItem` or `Shape` with a single path instead of one `Rectangle` per tick.

**Risk:** none for format or API.

**Rust:** no (QML).

---

## VIDEO-6: a visual-tool drag rebuilds the tool context and re-feeds libass on every pointer move

**Where**
- `src/application/visual_transform.cpp:639-664` (`context()`: `host.timebase()`, `core::decodeStyles(session->document())`, `findLine` over `document.lines()`).
- `src/application/visual_scale.cpp:244-250` and `:515-520` (`setVisual(true, host)` while dragging), `:821` (inside `overlay()`); `visual_rotation.cpp:146-786`; 32 `context(host)` call sites across 7 tool files.
- `src/ui/visual_tools_controller.cpp:837-861` (`updatePreview`), `src/application/visual_tools.cpp:343-355` (`Gesture::preview`), `src/app/application.cpp:2286-2292` (`setPreview` → `setSubtitles(rendererScript(...))`).

**What happens**
- On each drag step Scale and Rotation call `setVisual(true, host)`, which builds a `Context`. That means F ints for the timebase (VIDEO-4), a decode of **every** style line, and a linear scan with a by-value N-pointer vector to find the active line.
- The staged change then calls `updatePreview()`. `Gesture::preview` does `core::Document out = document;`, a full copy, then removes lines away from the shown time. The trimmed copy goes to `rendererScript` and `setSubtitles` → `prepare` (a fresh libass parse) → `render()` → `present()`, all on the GUI thread.
- The trim keeps the encode and the parse small. The full Document copy stays O(N).

**Evidence**
- Proved: the chain and the full copy before the trim.
- Inferred: per pointer move the full copy plus `decodeStyles` dominate on large scripts with many styles.

**Impact:** medium-high for typesetters. Drags feel slower as the script grows, even though only one line changes.

**Measure:** G with 200 styles plus V. Drag the Scale handle for 5 s. Record pointer → presented frame p95 and a trace split into `context`, `Gesture::preview`, `encodeAss`, `prepare` and `render`. Not covered.

**Fix sketch**
- Local fix: `Gesture::preview` should build the trimmed Document directly (copy only the lines it keeps and the header sections) instead of copying everything and then removing.
- Deeper module: a cached **ToolContext** owned by `VisualToolsController`. It is keyed by (session revision, draft serial, frame-times serial, frame) and holds the decoded styles, the timebase reference and the active line. Tools get `const ToolContext &` from the host instead of calling `context(host)`. Leverage: 32 call sites share one build. Locality: invalidation lives in one place.
- With VIDEO-1's SubtitleFeed, the preview becomes "replace these events" instead of a new track.

**Risk:**
- The visual tool tests are large (`visual_*_tests.cpp`, about 13k lines) and they pin behaviour.
- A cached context must be invalidated on style edits made in other panels.
- No API change.

**Rust:** later (visual tools are 17.8k lines; see the area verdict).

---

## VIDEO-7: a paused seek copies each decoded frame about eight times and finishes on the GUI thread

**Where**
- Helper: `src/helpers/media/media_helper.cpp:215-233` (`FFMS_CreateVideoSource(..., 1 /*threads*/, FFMS_SEEK_NORMAL)`, `FFMS_SetOutputFormatV2(... AV_PIX_FMT_BGRA ... FFMS_RESIZER_BICUBIC)`), `:277-299` (`frame`).
- Framing: `src/backends/helper_protocol.cpp:28-41` (`encode`), `:44-80` (`Decoder::feed` / `next`), `:101-114` (`Writer::raw`), `:151-160` (`Reader::bytes`).
- Host: `src/backends/helper_host.cpp:84-140` (`readOutput`), `src/backends/ffms_indexed_source.cpp:300-336` (`frame`).
- Session: `src/application/video_session.cpp:295-324` (`showFrame` → `render()` → `present()`).

**What happens, per paused frame (seek, step, scrub)**
1. FFMS2 decodes with **one** decoder thread (the `1` argument) and swscale converts to BGRA with bicubic on the CPU.
2. `memcpy` into an owned `pixels` vector.
3. `Writer::bytes` → `m_out.insert` (grows without `reserve`, so it reallocates several times).
4. `encode(Frame)` → `out.insert(payload)`.
5. `write()` to the pipe (kernel).
6. QProcess's internal buffer, then `readAllStandardOutput()` into a `QByteArray`.
7. `Decoder::feed` → `m_buffer.insert`.
8. `Decoder::next` → `f.payload.assign`.
9. `Reader::bytes()` → a new `std::vector<std::byte>` for `IndexedFrame::bgra`.

Steps 6 to 9 run on the GUI thread (`FfmsIndexedSource` lives there: "Needs its owner thread's Qt event loop", `ffms_indexed_source.h:17-18`). Then `VideoSession::showFrame`'s callback calls `render()`, a libass `renderOverlay`, synchronously on the GUI thread, and then `present()`.

- The presenter already has a GPU Y'CbCr path (`ycbcr_node.cpp`, R8/RG8 planes), but only player frames use it. Indexed frames always arrive as BGRA, so the CPU conversion in the helper is never avoided while paused.
- Side bug: `kMaxPayload = 64u << 20` (`helper_protocol.h:15`). A BGRA frame bigger than 64 MiB, so more than about 16.7 Mpixel (for example 7680×4320), is a protocol violation. `Decoder` then sets `m_failed` and every later frame fails.

**Evidence**
- Proved: the thread count, BGRA output, every copy listed, the GUI-thread receive and render, and the 64 MiB cap.
- Arithmetic: about 8 × frame bytes of user-space copying per seek (66 MB at 1080p, 265 MB at 4K UHD). Timings are not measured.
- Inferred: single-threaded decode dominates GOP-long seeks on HEVC/AV1 4K, and the copies plus the GUI-thread libass render dominate short seeks.

**Impact:** high. Seek is a contract gate (500 ms warm). Scrubbing and frame stepping feel it on every step, and the GUI thread is blocked while bytes are copied and libass draws.

**Measure**
- V (1080p H.264) and a 4K HEVC 10-bit stress file: 1,000 seeded random seeks → correct frame (contract V metric). Record p95/p99, GUI-thread time in `HelperHost::readOutput` and `VideoSession::render`, and helper CPU.
- Also: hold the step key for 10 s and count presented frames.
- Not covered in `tests/perf`.

**Fix sketch**
1. Local fix: pass a thread count to `FFMS_CreateVideoSource` (for example `idealThreadCount`, capped). FFMS2 keeps exact frames with threads. Verify with the frame-identity fixtures.
2. Local fix: `reserve` in `Writer`; in `Reader::bytes()`, move out of the payload when the blob is the payload's tail. That removes two copies with no protocol change.
3. Deeper module: a **frame transport** seam. The helper writes frames into a shared-memory ring the host maps (protocol stays v1 by sending a handle message only when both sides advertise it, else bytes as now). `IndexedFrame` then holds a lease on a ring slot instead of a `vector`. That removes steps 2–9 and the 64 MiB cap.
4. Deeper module: let the helper send Y'CbCr planes (it already knows `PixelFormat`), and let indexed frames use the `YcbcrNode` path the player already uses. BGRA stays the fallback when `ycbcrSupported(rhi)` is false.
5. Local fix: render the paused overlay on the `PlaybackPipeline` worker (it already does this for player frames) instead of in the GUI-thread callback.

**Risk:**
- Exact-frame identity after threading the decoder (#241/#1076 history; the V fixture pins frame identities).
- The media protocol stays version 1 (card #1671). A shared-memory path must be an optional capability inside v1.
- Colour must stay identical to the FFMS2 BGRA path (`LegacyColourMatrix` rules, ADR 0016). `video_frame_bgra_tests.cpp` and `overlay_blend_tests.cpp` are the oracles.

**Rust:** later. The earlier audit ranked the media helper "Now" (`rust-migration-audit.md:241`). It still has no Qt and its own process, but a Rust rewrite through FFMS2's C API removes none of these copies. Fix the transport first. A Rust helper then inherits it.

---

## VIDEO-8: "screen size" subtitles grow the overlay with the zoom, up to 7680×4320, and every resize or zoom step reallocates and redraws on the GUI thread

**Where**
- `src/ui/video_presenter.cpp:291-307` (`updateScreenSize`: `target.width() * m_frameSize.width() / source.width() * dpr`).
- `src/application/subtitle_render.cpp:44-55` (`overlaySizeFor`, capped at `kMaxWidth = 7680, kMaxHeight = 4320`).
- `src/backends/overlay_blend.cpp:256-283` (`OverlayBuffers::setSize` clears, `acquire` keeps up to `kKept = 4`).
- `src/application/video_session.cpp:27-38` (`setScreenSize` → `render(); present();`).
- Setting: `video.previewSubtitlesAt` (default 0 = video size, `src/application/settings.cpp:458`).

**What happens**
- With "Preview subtitles at: screen size", the overlay size is the on-screen size of the **whole** frame, including the part a zoom pushes off screen. Zooming into a 1080p video in a 1,000-pixel-wide view at 4× gives a 4,000-pixel-wide overlay, capped at 7680×4320.
- Each overlay buffer is width × height × 4 bytes, so at the cap 132,710,400 bytes. `OverlayBuffers` keeps up to 4, and the presenter makes a BGRA8 texture of the same size.
- Every size change (each zoom step, each pixel of a window or splitter drag) runs `m_buffers.setSize` → `m_buffers.clear()`, then allocates and zero-fills a new buffer, renders libass at the new size synchronously on the GUI thread, and creates a new texture of the new size (`video_presenter.cpp:76-100`).
- During playback, if every kept buffer is still held (shown, ahead, presenter lease), `acquire` drops the oldest from the list and allocates a fresh one.

**Evidence**
- Proved: the formula, the cap, `kKept = 4`, clear on resize, and the synchronous render.
- Arithmetic: up to 4 × 132.7 MB = 531 MB CPU plus about 133 MB GPU at the cap. Default users (video size) hold 4 × frame bytes: 33 MB at 1080p, 133 MB at 4K.
- Inferred: churn under playback when all 4 buffers are held. Not measured.

**Impact:** medium. The setting is opt-in, but when it is on, zoom and resize are the paths where RSS spikes. The contract's memory gate (≤32 MiB idle growth over open/edit/zoom/close cycles) names zoom explicitly.

**Measure:** setting on, V loaded, zoom 1× → 8× → 1× five times, then drag the splitter for 5 s. Record Linux PSS / Windows private bytes and GPU allocation (contract memory method), plus frame interval during the drag. Not covered.

**Fix sketch**
- Local fix: clip the rendered overlay to the visible source rectangle. libass can render the visible window only (`ass_set_frame_size` = visible size plus a margin, with an offset through `ass_set_margins` or the fork's frame atlas, `LIBASS_HAS_FRAME_ATLAS`, which is required but unused).
- Local fix: throttle size changes. Keep showing the old overlay scaled while the size changes, then render once it settles (the 0 ms timer pattern).
- Local fix: hold size-class buffers (round up to 64 px) so a drag does not reallocate per pixel.

**Risk:** the rendered pixels at a given zoom must not change. The `screen_4k.video_1080p` perf case and `libass_renderer_tests` cover scaled rendering. The style-manager preview shares `previewSubtitlesAt`.

**Rust:** no (adapter over libass and Qt RHI).

---

## VIDEO-9: per-line lookups by id scan a fresh vector of every line

**Where**
- `src/core/include/hikari/core/document.h:201` (`std::vector<const LineRecord *> lines() const`).
- Video-area callers on hot paths: `src/ui/visual_tools_controller.cpp:1201` (`currentWarning`), `src/app/application.cpp:2297-2305` (`visualRole`, per editor-selection query), `src/application/visual_transform.cpp:669-675` (`findLine`), `src/application/visual_position.cpp:690-692, 727-737`, `src/application/visual_drawing.cpp` (2 sites), `visual_clip.cpp`, `visual_all_tags.cpp`, `visual_script.cpp`, `visual_tools.cpp`.

**What happens:** `Document` has no id → record lookup. Each caller calls `lines()`, which allocates and fills N pointers, then scans. Inside loops (VIDEO-3) that becomes T×N per call.

**Evidence:** proved by the signature and the call sites. This is the CORE area's module; it is listed here because the video paths call it per frame and per pointer move.

**Impact:** medium. It multiplies VIDEO-3 and VIDEO-6.

**Measure:** heaptrack allocation count from `Document::lines` during VIDEO-3's playback scenario.

**Fix sketch:** deeper module in core. Add `const LineRecord *Document::line(LineId) const` backed by an id → index map kept by the mutators. Also add an `eachLine(fn)` or a `std::span` view so iteration does not allocate. Leverage: every visual tool and controller benefits through one interface.

**Risk:** the Document's mutators must keep the index in sync. That belongs to the CORE audit, and to #1664 (large-file open), which touches Document construction.

**Rust:** later. It moves with the Document in #1311 Track A step 6.

---

## VIDEO-10: the overlay texture is uploaded again on every played frame even when libass drew nothing new

**Where:** `src/backends/libass_renderer.cpp:370-376` (unchanged frame returns the same buffer), `src/ui/video_presenter.cpp:57-64, 101-118, 467-481`.

**What happens**
- When `ass_render_frame` reports `change == 0`, libass hands back the **same** shared buffer (`frame.pixels = OverlayPixels(m_buffers.shown()->bytes)`).
- The presenter still calls `texture->setOverlay(...)` for every presentation. `commitTextureOperations` then uploads `visible.united(m_content)` without checking `OverlayPixels::sameBuffer`, and without using `OverlayFrame::changed`.
- A static sign that covers half the screen is re-uploaded at the frame rate.

**Evidence**
- Proved: no sameness check in the upload path.
- Arithmetic: bounds area × 4 bytes per frame.

**Impact:** low-medium. It costs GPU bandwidth and render-thread time for heavy typesetting during playback.

**Measure:** play V with a full-frame static sign. Compare `VideoPresenter::uploadStats().overlayUploads` per second against the number of distinct overlay buffers. The counters exist already. Not in `tests/perf`.

**Fix sketch:** local. In `updatePaintNode`, skip `setOverlay` when `node->overlayLease` shares the buffer with the new overlay (`pixels.sameBuffer`) and the size is the same. Upload only `OverlayFrame::changed` rectangles otherwise.

**Risk:** none for format. Buffer reuse in `OverlayBuffers` must not hand out a buffer the presenter still shows (it checks `use_count() == 1`, and the node holds a lease, so this holds).

**Rust:** no.

---

## VIDEO-11: VSFilter (CSRI) scans and premultiplies the whole frame on every render

**Where:** `src/backends/csri_renderer.cpp:110-165` (`prepare`), `:167-266` (`render`); `src/backends/overlay_blend.cpp:285-340` (`premultiplyStraightAlpha`).

**What happens**
- Each `render` runs `premultiplyStraightAlpha` over all W×H pixels to premultiply and find bounds.
- In the `BGR_` fallback it renders twice (once on black, once on a white buffer it refills every call), then loops over every pixel in scalar code.
- There is no "unchanged" shortcut like libass's `change == 0`, so every frame is redrawn and rescanned.
- `prepare` closes the instance and reopens it from the whole script (`openMem`) on every edit. There is no track cache.

**Evidence:**
- Proved: the full-frame loops and the reopen per prepare.
- Inferred: VSFilter cost itself dominates, but the scan is pure overhead.

**Impact:** medium for Windows users who choose VSFilter or VSFilterMod. Not for libass users.

**Measure:** Windows (Winix VM), V with VSFilterMod: playback frame interval p95 and time in `CsriRenderer::render` split into the CSRI call and the scan. `csri_renderer_tests.cpp` exists for correctness only.

**Fix sketch:**
- Local fix: fill `white` once per size, not per call.
- Local fix: SIMD the premultiply (the zero-word skip already exists).
- Deeper fix: ask VSFilterMod's `csri` extension for the dirty rectangle where available.

**Risk:** pixel-exact parity with legacy VSFilter output (`csri_vsfiltermod_tests.cpp`).

**Rust:** no. It is Windows COM/DLL glue.

---

## VIDEO-12: player frames are read back and narrowed on the CPU

**Where:** `src/backends/video_frame_bgra.cpp:91-108` (`viaImage`), `:110-209` (`videoFrameToBgra`), `:211-296` (`videoFrameToYcbcr`); `src/app/application.cpp:1568-1580`.

**What happens**
- Each QMultimedia frame is `map(ReadOnly)`ed. For a hardware-decoded frame that is a GPU → CPU readback (Qt behaviour).
- The frame is then copied into a pooled buffer as 8-bit planes. 10-bit and 16-bit formats go through a scalar `narrow()` per sample.
- An unsupported pixel format goes through `frame.toImage()`, `convertToFormat(RGB32)`, a row `memcpy` and a per-pixel alpha loop.
- After that, the planes are uploaded to the GPU again (`ycbcr_node.cpp:37-69`). So the round trip is GPU → CPU → GPU.

**Evidence**
- Proved: the copy loops and the scalar narrowing.
- Inferred: whether `map` is a readback depends on the Qt Multimedia backend and hardware decoding settings. Not measured.

**Impact:** medium for 4K and 10-bit (HEVC/AV1) playback. Low for 1080p 8-bit.

**Measure:** play a 4K HEVC 10-bit file 60 s. Worker-thread time in `videoFrameToYcbcr`, `PlaybackPipeline::Counters::superseded` (dropped frames), and frame interval p95 (contract A/V method).

**Fix sketch**
- Local fix: SIMD the 16 → 8-bit narrowing, with a byte oracle against the scalar loop.
- Deeper module: when the `QVideoFrame` is texture-backed, bind its texture directly in the presenter's scene graph node and skip the map, the way Qt Multimedia's own video output does. The exact Qt 6.12 API needs checking; it is private or semi-public in older Qt versions. That keeps the overlay node separate as it is now. The seam is `PresenterPort`: a new `Presentation` variant "GPU frame lease" next to "CPU planes".

**Risk:** colour-matrix rules (the `LegacyColourMatrix` override must still apply, so the GPU path needs the same shader). DirectShow stays CPU.

**Rust:** later for the narrowing kernels (tiny, Qt-free, byte-checkable). No for the Qt adapter.

---

## VIDEO-13: the presenter's CPU Y'CbCr fallback allocates a new full frame every frame

**Where:** `src/ui/video_presenter.cpp:410-425`, `src/application/ycbcr_frame.cpp:60-99`.

**What happens:** when `ycbcrSupported(rhi)` is false but a planar frame arrives, `updatePaintNode` does `auto converted = std::make_shared<application::IndexedFrame>(); ycbcrToBgra(*bgra, *converted)`. That is a fresh frame-bytes allocation per frame, on the render thread, outside the `FramePool`.

**Evidence:**
- Proved: the allocation.
- Inferred: rare in practice, because `convertsYcbcr()` turns planar delivery off once the node reports no support (`application.cpp:1571`), so it mostly hits the first frames after a switch.

**Impact:** low.

**Measure:** force `ycbcrSupported` false (a GL ES device without RG8) and count `cpuConvertedFrames` per second.

**Fix sketch:** local. Keep one converted frame in the `PresentNode` and reuse its buffer.

**Risk:** none.

**Rust:** later (tiny kernel).

---

## VIDEO-14: the libass track cache and the app keep up to four copies of the script

**Where:** `src/backends/libass_renderer.cpp:59-61` (`kTracks = 3`, `kTrackBytes = 128u << 20`), `:155-170` (`show`); `src/app/application.cpp:2992-2995` (`activeMedia().videoScript`).

**What happens**
- `prepare` keeps up to three parsed `ASS_Track`s (current plus two older), cut when their script bytes pass 128 MiB.
- The app keeps the last script's encoded bytes in `videoScript` only to compare them on the next refresh.
- Together with the Document, the same subtitles live in memory as Document records, encoded bytes, and up to three libass parses, per window.

**Evidence**
- Proved: the cache limits and the extra byte copy.
- Inferred: a libass track's size is a multiple of the script size (parsed events plus strings). Not measured.

**Impact:** low-medium. It matters for very large karaoke scripts (tens of MB).

**Measure:** heaptrack peak after opening a 30 MB ASS with V and making 3 edits. Attribute bytes to `ass_read_memory` and to `videoScript`.

**Fix sketch:** local. Replace `videoScript` with the 64-bit hash plus length that `LibassRenderer` already computes (`scriptHash`); compare that instead. Lower `kTracks` to 2 (current and previous, which covers undo/redo toggling).

**Risk:** a hash collision would skip one real update. xxHash64 plus length makes that negligible but not zero; keep a full compare when the hashes match.

**Rust:** no.

---

## VIDEO-15: small per-request copies

**Where**
- `src/application/video_sources.cpp:530-550`: each dummy-video frame request copies the cached frame (`f.bgra = m_frame`, frame bytes).
- `src/application/subtitle_render.cpp:23-41`: `compositeOverlay` is a scalar per-pixel blend, used by `requestFrame(withSubtitles)` (snapshots, frame bake, video analysis).
- `src/app/application.cpp:5121-5125` and `src/application/keyframe_files.cpp:9-21`: the keyframe file is read with `QFile::readAll` on the GUI thread, then each line is copied into a `std::string` before parsing (x264 2-pass stats files can be tens of MB).
- `src/backends/libass_renderer.cpp:280-332`: with the render-cost panel on, `count()` walks every event and rescans its text per frame. The panel is opt-in.

**Evidence:** proved. Sizes are input-dependent: frame bytes, or keyframe-file bytes × 2.

**Impact:** low each.

**Measure:**
- Dummy video: step 1,000 frames, allocations per step.
- Keyframes: load a 50 MB x264 stats file and record GUI blocked time.

**Fix sketch:**
- Local fix: share the dummy frame (`IndexedFrame` holding a `shared_ptr<const std::vector>` would also help VIDEO-7).
- Local fix: parse keyframes from `std::string_view` lines.
- Local fix: reuse `blendAssBitmap`-style SIMD for `compositeOverlay`.

**Risk:** none.

**Rust:** yes for `parseKeyframes`. It is a small, Qt-free parser of untrusted bytes with a trivial oracle (vector of ints) and an obvious fuzz target. It is not a speed win. Later for the rest.

---

## Area map

| Module | Files | Lines | Covered |
|---|---|---|---|
| Media helper (`src/helpers/media`) | 4 | 1,207 | read: open, frame, batch entry |
| FFMS source and framing (`ffms_indexed_source`, `ffms_matroska`, `helper_host`, `helper_protocol`) | 4 | 1,463 | read (matroska skimmed) |
| DirectShow (`src/backends/directshow`, `application_directshow`) | 7 | 1,573 | skimmed: frame delivery uses `FramePool`, no finding |
| Subtitle renderers (`libass_renderer`, `csri_renderer`, `csri_loader_win`, `subtitle_renderer_selection`, `overlay_blend`, `subtitle_render`) | 6 | 1,347 | read |
| Frame conversion (`yuv_bgra`, `ycbcr_frame`, `video_frame_bgra`, `ycbcr_node`) | 4 | 785 | read |
| Session and timing (`video_session`, `playback_pipeline`, `seek_throttle`, `video_sources`, `keyframe_files`, `video_timing`, `transport_coordinator`) | 7 | 2,889 | read (`video_timing` skimmed; `transport_coordinator` is not wired into the app) |
| UI video (`video_presenter`, `video_controller`, `video_view_controller`, `video_fullscreen_controller`, `Video*.qml`) | 20 | 4,346 | presenter and controller read; QML scanned for Repeater, Canvas, layers and effects |
| Visual tools, application (`visual_*.cpp`) | 16 | 17,772 | overlay, warning, context and preview paths read; tool maths not read |
| Visual tools, UI (`visual_tools_controller`, `Visual*.qml`) | 13 | 3,963 | controller read; `VisualOverlay.qml` read; other QML scanned |
| App wiring (`application_video`, `application_video_timing`, video parts of `application.cpp`) | 2 + parts | 742 + parts | read where they touch the pipeline |
| Other video features (`frame_bake`, `video_snapshot`, `video_analysis`, `video_fullscreen`, `video_matrix`, `video_properties`, `video_details`, `align_to_video`, `libass_font_service`) | 9 | 2,752 | skimmed |

**Only skimmed:**
- `src/helpers/media/frame_batch.cpp` and the audio half of `media_helper.cpp` (AUDIO area);
- `src/backends/ffms_matroska.cpp`, `src/backends/libass_font_service.cpp`, `src/backends/csri_loader_win.cpp`;
- `src/application/video_timing.cpp`, `frame_bake.cpp`, `video_snapshot.cpp`, `video_analysis.cpp`, `align_to_video.cpp`;
- the geometry and maths inside `visual_perspective.cpp`, `visual_all_tags.cpp`, `visual_drawing.cpp`, `visual_clip.cpp`, `visual_gradient.cpp`, `visual_shift.cpp`, `visual_text_on_path.cpp`;
- `VideoFullscreen.qml` outside the ticks bar;
- `VisualToolBar.qml` (it already caches its Repeater model by a shape string);
- the DirectShow player state machine.

## Top 5

1. **VIDEO-1:** each keystroke and commit copies and re-encodes the whole Document and libass re-parses it on the GUI thread, even with no video open.
2. **VIDEO-7:** a paused seek is single-threaded decode, CPU BGRA, about 8 frame-sized copies, and a GUI-thread receive and libass render. There is a 64 MiB frame cap.
3. **VIDEO-2:** one coarse `VideoController::changed` per played frame fans out to about 20 listeners and every QML binding on 25+ properties.
4. **VIDEO-3:** while playing, visual tools scan every line twice and repaint a full JS Canvas each frame. Position's overlay is T×N.
5. **VIDEO-6:** a visual-tool drag rebuilds styles, the timebase and a full Document copy per pointer move before a fresh libass parse.

## Rust verdict for the area

Not now for the hot paths. Nearly every cost here comes from design: whole-document re-feeds, a coarse change signal, per-call rebuilds, copies through the IPC, and a JS Canvas. A Rust port that keeps the same seams keeps the same costs. Fix the seams first (SubtitleFeed, frame transport, ToolContext, the split signal). Then each Rust step inherits the faster interface.

- **Yes, small and cheap now:** `parseKeyframes`. It is Qt-free, parses untrusted bytes, and its oracle is a vector of ints. Add a fuzz target. The gain is safety, not speed.
- **Later:**
  - The media helper. It is still the cleanest Rust candidate in the area (own process, protocol v1, `indexed_source_tests` as a black box, per the 2026-11-18 audit), but only after the frame transport fix in VIDEO-7. Otherwise the port carries the copies over.
  - The framing (`helper_protocol`). Its copy fixes belong in the same change as the #1311 framing trial.
  - The Y'CbCr and narrowing kernels (`yuv_bgra`, `ycbcr_frame`, the narrowing in `video_frame_bgra`). They are tiny, byte-checkable and SIMD, so there is no speed gain.
  - The visual tools (17.8k lines of Qt-free maths with large test suites). They move with the Document (#1311 Track A step 6) because every tool reads it.
  - `VideoSession` and `PlaybackPipeline`. They are Qt-free state machines and move after the Document.
- **No:**
  - `libass_renderer`, `overlay_blend`, CSRI and DirectShow: thin adapters over C libraries or COM.
  - The presenter, `ycbcr_node` and the visual overlay item: Qt Quick scene graph, Track B.

The cxx seams, when they come:
- the media helper needs no cxx; it is a process behind `media_protocol` v1;
- `parseKeyframes(&[u8]) -> Vec<i32>` is one cxx function;
- the visual tools sit behind a `VisualHost` trait mirrored by a cxx bridge that hands a `ToolContext` by reference, and that only becomes possible after the ToolContext deepening in VIDEO-6.
