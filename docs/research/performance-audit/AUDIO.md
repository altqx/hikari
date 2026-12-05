# AUDIO: performance and memory audit

Card: altqx/hikari#1671. Source: origin/main at c0a3032e0, read only. All paths are under `src/` unless they say otherwise.

Words used: **revision** is `AudioController::m_revision`. Each `redraw()` bumps it (`ui/audio_controller.cpp:1074-1082`). The display item rebuilds its whole scene when the revision changes. **w × h** is the audio display's size in pixels. **samples** is `AudioView::samples()`, the samples per pixel column. It goes up to `rate × 120 / 500` when fully zoomed out (`application/audio_display.cpp:603-604`).

## What is already right

These were checked and need no change:

- **The PortAudio callback does no blocking work.** It reads a lock-free SPSC ring (`backends/audio_ring.cpp:30-40`) and publishes the clock with a fence (`backends/audio_output_engine.cpp:97-101`). There is no lock, allocation or I/O on the callback thread.
- **Waveform columns are cached.** `AudioController::columns()` keys them by serial, start, size, samples and scale (`ui/audio_controller.cpp:849-860`).
- **Zoomed out, the waveform reads the peak table, not raw samples** (`application/audio_display.cpp:519-527`).
- **Onset detection runs on its own thread and can be cancelled** (`ui/audio_controller.cpp:1583-1608`).
- **The RAM cache grows in 4 MiB blocks**, so there is no big reallocation (`application/audio_display.cpp:44-88`).
- **The display uses scene-graph geometry, not `QQuickPaintedItem`**, except on the software backend (AUDIO-14).

---

## AUDIO-1: the spectrum is re-rendered and re-uploaded whole on every scroll, zoom and redraw

- **Where:**
  - `ui/audio_controller.cpp:810-839` (`spectrumImage`), `:862-876` (`scene`)
  - `ui/audio_display_item.cpp:165-174` (`view.copy()`), `:242-251` (`createTextureFromImage`), `:562-625` (`updatePaintNode`)
  - `application/audio_spectrum.cpp:243-300` (`fill`), `:302-393` (`render`)
- **What happens:**
  - `spectrumImage()` keys the image on `m_view.position() * m_view.samples()`. Each scroll step changes the key. A new w × h BGRA image is then allocated and painted in full: `image->bgra.assign(std::size_t(w) * h * 4, 0)` and `m_spectrum->render(...)`.
  - The render loop does, per column, a max over 1024 bins (`:351-379`). On the log curve it makes two `std::pow` calls per pixel (`logBand`, `:339`, `:357-358`).
  - A cache miss in `fill()` starts fresh threads: `std::vector<std::jthread> pool; ... pool.emplace_back(work, t, workers)` (`:294-296`). This happens on every scroll that reaches new sub-caches.
  - Every revision rebuilds all nodes, even when the spectrum key has not changed. `describe()` makes a deep copy, `out.items.emplace_back(Drawing::Picture{view.copy(), ...})`. `buildNodes()` then calls `window->createTextureFromImage(p->image)`, which uploads a new texture.
  - Revisions come from: each wheel step, each scrollbar drag event (`setScrollPosition`, `:841-847`), each mouse move while dragging a boundary, each karaoke syllable passed during playback (`playbackStateChanged`, `:1046-1051`), each auto-scroll page during playback (`tick`, `:1024-1025`) and each editor keystroke (AUDIO-4).
  - `scene()` is called from `updatePaintNode()` (`ui/audio_display_item.cpp:565-569`, `:621`). That runs in the scene-graph sync, while the GUI thread is blocked.
  - What the user sees: with the spectrum on, scrolling, dragging a line boundary and playback stutter. The cost grows with the panel size.
- **Evidence:**
  - Proven: a full re-render whenever the key changes, a texture per revision, a thread pool per cache miss, and the work running in `updatePaintNode`.
  - Inferred: this is the main cost of spectrum mode. ADR 0010 asked for "cached texture tiles for the spectrogram", and the code does not have them.
  - Bytes per revision: w × h × 4 for the copy, and the same again for the upload.
- **Impact:** high. It runs per scroll step and per drag event, and it blocks both threads.
- **Measure:**
  - Open a 24-minute 48 kHz stereo file with the spectrum on, in a 2000 × 300 panel.
  - Script 100 wheel scrolls and 100 boundary-drag moves.
  - Record frame times from `QSG_RENDER_TIMING=1`, the sync time in `updatePaintNode`, and `transformedLines()`.
  - Nothing in `tests/perf` covers this. Add a `ui_perf` case: an `AudioController` with noise audio, scrolled N times, timing `scene()`.
- **Fix sketch:** this needs a deeper module, called **SpectrumTiles** below.
  - Give each tile a fixed width in columns. Key it by (serial, samples, curve, scale, overlaps, tile index).
  - Render tiles on a worker, using one long-lived pool.
  - Give the presenter one `QSGImageNode` per tile and move the nodes when the view scrolls. Upload a tile only when it is new.
  - Keep the spectrum texture node out of the per-revision rebuild (see AUDIO-3).
  - Smaller local fixes: keep a persistent pool instead of `jthread`s, and keep the last texture while `m_spectrumImage` is unchanged.
- **Risk:**
  - Pixel parity with legacy (ADR 0005). `render` maps lines to columns with `imgcol = imgwidth * k / sampleRange`. Its MUST KILL note says neighbouring lines both paint their shared column and the later one wins.
  - Tiles must use the same global line-to-column map. Otherwise pixels move at tile edges. A byte oracle against today's `render()` output over the same range can check this.
  - No plugin API impact. No open card collides.
- **Rust:** later. The win is caching and threading, not the language. The FFT and palette are good byte-oracle candidates (see the verdict).

## AUDIO-2: in tap mode the tap lane rebuilds every delegate 60 times a second

- **Where:**
  - `ui/audio_controller.cpp:1030-1034` (`tick`: `if (m_tapState == TapTapping) { ... emit tapSpansChanged(); }`)
  - `ui/audio_controller.cpp:1815-1829` (`tapSpans()` builds a new `QVariantList` of `QVariantMap`s)
  - `ui/Main.qml:6793-6855` (`Repeater { model: audioTapLane.spans ... }`, where each delegate holds a `Canvas`, a `Rectangle` and a `Label`)
- **What happens:**
  - `m_playTimer` fires every 16 ms (`:64-66`). In tap mode each tick emits `tapSpansChanged`.
  - The Repeater gets a new JS array each time. It destroys and re-creates every span delegate. Each new delegate's `Canvas` runs its JS `onPaint`, which draws hatching in a loop (`ctx.moveTo/lineTo` every 6 px).
  - Every span also calls `visibleText()` and `xAtMs()` twice per tick.
  - What the user sees: tap timing is the most latency-sensitive tool. It can stutter and drop key timing on long lines and slower machines.
- **Evidence:**
  - Proven: the emit on every tick, a new list on every read, and a Repeater over a `var` model (a model reset).
  - Inferred: the delegate churn costs more than the audio scene itself.
- **Impact:** high. It runs at 60 Hz, for the whole tap session, in a timing-critical mode.
- **Measure:**
  - Tap a 20-syllable line at speed 1.
  - Record `QSG_RENDER_TIMING` frame times, delegate creation counts (QML profiler, "Creating"), and the CPU of the GUI thread.
  - Not covered by `tests/perf`.
- **Fix sketch:** a local change.
  - Emit only when the spans changed. Only the held span's `x2` grows each tick.
  - Better: expose the spans as a `QAbstractListModel` with stable rows. The held row gets `dataChanged`, and new taps get `beginInsertRows`.
  - Replace the hatching `Canvas` with a `Rectangle` or a shader, or paint it once per size.
- **Risk:** low. The `objectName`s `audioTapSpan<n>` and `audioTapGap` are used by UI tests. Keep them.
- **Rust:** no. This is QML and model churn.

## AUDIO-3: each revision rebuilds the whole audio scene graph and lays out all its text again

- **Where:**
  - `ui/audio_display_item.cpp:618-622` (`clear(node->image); build(...)`), `:159-214` (`describe`: a new `QTextLayout` per text shape), `:226-263` (`buildNodes`: a new `QSGGeometryNode` and material per colour run, and nine `QSGTextNode`s per outlined text), `:566-567` (a new `QFontMetrics` per measured string)
  - `ui/audio_display_item.cpp:383-386` and `application/audio_karaoke.cpp:831-842` (each karaoke syllable is measured by converting UTF-16 to UTF-8 to `QString`, then calling `QFontMetrics(...).horizontalAdvance`)
  - `ui/audio_controller.cpp:507-533` (`marks()` copies `m_keyframes`, rebuilds `legacyInactiveLines` over all lines, and copies every syllable's text)
  - `application/audio_display.cpp:964-971` (one `AudioShape` per waveform column; each holds a `std::string` and a `shared_ptr`)
  - Cursor: `ui/audio_display_item.cpp:623-624` rebuilds the cursor nodes on every hover move. The time label is outlined (`application/audio_display.cpp:1131-1132`), so it makes nine text nodes and a new `QTextLayout` per mouse move.
- **What happens:**
  - Any `redraw()` deletes all child nodes and builds them again from a fresh `std::vector<AudioShape>`, inside `updatePaintNode`.
  - The waveform columns are cached, but the shapes, vertices, text layouts and nodes are not. Nothing tells the presenter which layer changed: the waveform, the marks, the karaoke boxes or the timescale.
  - It runs per mouse move while dragging, per wheel step, per syllable during karaoke playback, and per keystroke (AUDIO-4).
  - What the user sees: dragging boundaries feels heavier than it needs to, most on wide panels and in karaoke mode with many labels.
- **Evidence:**
  - Proven: the full rebuild and the per-call `QFontMetrics` and `QTextLayout`.
  - Inferred: text layout and node churn cost more than the geometry. That needs a profile.
  - Shapes per revision ≈ w (waveform) + 2 × inactive lines on screen + timescale labels + 4–6 per syllable.
- **Impact:** medium-high. It is per interaction event, on both threads.
- **Measure:**
  - Drag the end boundary across 1000 px in karaoke mode on a 30-syllable line.
  - Measure the time in `updatePaintNode` (Tracy or `QElapsedTimer` logging), node allocations (heaptrack) and frame time.
  - Not covered by `tests/perf`.
- **Fix sketch:** this needs a deeper module, called **AudioDisplayLayers**.
  - The Qt-free side returns layers, each with its own revision:
    - `waveform` (columns, or spectrum tiles);
    - `marks` (selection, inactive lines, keyframes, video frame);
    - `karaoke`;
    - `timescale`;
    - `cursor`.
  - The QSG adapter keeps one node subtree per layer and rebuilds only the layers whose revision moved.
  - Cache text layouts by (string, font).
  - Draw the outline once, not as eight extra nodes. For example, use `QSGTextNode::setStyle(QQuickText::Outline)` or a distance-field outline.
  - The software adapter (AUDIO-14) sits behind the same seam.
- **Risk:**
  - Visual parity with legacy. The shapes stay the same and only their grouping changes.
  - The UI tests that read the scene must keep `audioScene()` as the reference.
- **Rust:** later. The scene maths is Qt-free, but the cost is in the Qt presenter.

## AUDIO-4: every editor keystroke walks all Lines for the audio box and forces a reselect and redraw

- **Where:**
  - `app/application.cpp:2153-2165` (`LineEditorController::changed` → `refreshAudio()`)
  - `app/application.cpp:1900-1930` (`refreshAudio`)
  - `app/application.cpp:4120-4125` (`shownLines()`)
  - `ui/audio_controller.cpp:259-269` (`setLines`), `:271-…` (`reselect`)
- **What happens:**
  - On each keystroke, `refreshAudio()` builds an `AudioLineSpan` for every Document line. Before that, `shownLines()` copies the Grid's shown ids into a `std::set<core::LineId>`, one node allocation per shown line, and looks up every line in it.
  - The key is `std::tuple(target->value, activeId->value, session->revision())`. The revision changes with every edit, so `select` is true. `setLines` then skips its "unchanged" early return and calls `reselect()` → `redraw()`.
  - Each keystroke therefore costs O(n log n) over the whole Document, plus a full audio scene rebuild (AUDIO-3). With the spectrum on, it adds a spectrum texture upload (AUDIO-1).
  - `setActiveText` also converts the active line to UTF-16 on every call.
  - What the user sees: typing lag that grows with the Document's line count while audio is open.
- **Evidence:**
  - Proven: the per-keystroke call chain and the revision in the key.
  - Inferred: the cost of `shell().actionLines()`. The Grid area should check it.
  - Allocations per keystroke ≈ shown lines (the set) + n × 12 bytes (the spans vector).
- **Impact:** medium-high. It runs per keystroke and scales with Document size.
- **Measure:**
  - Open a 10 000-line `.ass` file with audio. Type 200 characters in the line editor.
  - Measure the time per key event (`QElapsedTimer` around `refreshAudio`) and allocations (heaptrack).
  - `tests/perf/subtitle_perf.cpp` covers Document load, not this path.
- **Fix sketch:** a local change.
  - Leave `session->revision()` out of the reselect key. Reselect only when the active line or target changes, or when its times change.
  - Build the spans only when line times or visibility change. The Document can give a times revision.
  - Pass a shown-bitmap or a sorted vector instead of a `std::set`.
- **Risk:**
  - Behaviour: today, every edit re-grabs the selection from the line (`grabTimesOnSelect`). Check that legacy re-grabs only on line change, not on text edits, before changing the key.
  - This collides with the EDITOR and GRID area findings. Coordinate them.
- **Rust:** no.

## AUDIO-5: reopening audio rescans the whole file for peaks on the UI thread, and the waveform waits for the full scan

- **Where:**
  - `application/audio_box.cpp:356-359`, `:368-376` (`scanNext`, deferred with `QTimer::singleShot(0)` from `ui/audio_controller.cpp:63`)
  - `application/audio_display.cpp:383-407` (`scanStored`)
  - `application/audio_display.h:121` (`peaks()` returns null until `m_finished`)
  - `app/application_tabs.cpp:545-552` (switching to a tab with different audio calls `openAudio`)
- **What happens:**
  - A reused disk cache is read again from start to end, in 332 768-frame steps, one step per event-loop turn. Each step downmixes and appends peaks.
  - The waveform is not drawn until the whole scan ends: `scene()` returns `audioProgressScene` while the box is Loading (`ui/audio_controller.cpp:868-869`).
  - This happens on every reopen: switching between two tabs with different audio, reload, and session restore.
  - With "Load audio into RAM" on, there is no cache file, so every tab switch decodes the whole file again through the helper.
  - What the user sees: switching tabs shows a progress bar each time. Large files take seconds.
- **Evidence:**
  - Proven: the full scan on reuse, nothing persisted, the waveform gated on `m_finished`, and a reopen on each tab switch.
  - Disk read per reopen = rate × channels × 2 × seconds. For example, 48 kHz stereo for 24 min = 276 480 000 bytes.
  - Step count = frames / 332 768.
- **Impact:** medium. It runs per tab switch and per reopen, and grows with file length.
- **Measure:**
  - Two tabs, each with its own 24-minute audio. Switch 10 times.
  - Measure the time from the switch to the first waveform paint, and how long the GUI thread is busy (`perf` or Tracy).
  - Not covered by `tests/perf`.
- **Fix sketch:** a deeper module, called **PeakPyramid**.
  - It holds min/max levels at 256, 4096 and 65 536 samples. It is saved next to the cache file as `<cache>.peaks`, with a header naming the source, track, delay and length.
  - On reuse, load the pyramid instead of scanning. Draw the waveform from the levels that are ready.
  - Optionally keep the last N `DisplayAudio`s per window, keyed by path and track, so a tab switch costs nothing.
- **Risk:**
  - Cache files must stay readable by legacy. The `.w64` names and their raw layout must not change. Write the `.peaks` file beside them, and include it in `deleteOldAudioCache` trimming.
  - The Hikari API `audio.peaks` (`audioPeaks`, `application/audio_display.cpp:472-502`) keeps its output.
- **Rust:** yes, later. PeakPyramid is Qt-free and produces bytes that can be checked byte for byte. It is a good first media crate.

## AUDIO-6: audio loading is a serial, one-block-at-a-time round trip with UI-thread copies and per-sample work

- **Where:**
  - `application/audio_box.cpp:386-456` (`readNext` → `readSource` → wait → `appendFrames` → `readNext`)
  - `backends/helper_host.cpp:84-90` (`readAllStandardOutput`, then `m_decoder.feed`)
  - `backends/ffms_indexed_source.cpp:780-790` (`b.samples = in.bytes()`)
  - `application/audio_display.cpp:145-150` (`piece.samples.assign(...)`), `:338-368` (`appendFrames`: a mono copy, then `m_peaks.append`), `:15-27` (`WaveformPeaks::append`: `if (m_samples % m_block == 0)` per sample, with a `push_back` per block)
- **What happens:**
  - Only one `DisplayRead` is in flight at a time. The helper sits idle while the UI thread handles a block, and the UI waits while the helper decodes.
  - Each block is kBlockFrames = 332 768 frames, so 1 331 072 bytes for stereo. It is copied by:
    1. the pipe read;
    2. the frame decoder;
    3. `in.bytes()`;
    4. the store piece, or the RAM block;
    5. the mono vector.
  - Peak building does a 64-bit modulo for every sample.
  - What the user sees: slower audio loading, and a less smooth UI while loading.
- **Evidence:**
  - Proven: the serial chain, the copies and the per-sample modulo.
  - Copies per block ≈ 5 × block bytes. Modulo operations per load = rate × seconds. For example, 2 h at 48 kHz is 345.6 M.
  - Inferred: the share of the load spent on the UI side versus decoding. Measure it.
- **Impact:** medium. It runs per load, and the cost grows with file length.
- **Measure:**
  - Open a 2-hour 48 kHz stereo file with a cold index and a warm index.
  - Measure the wall time from open to Ready, the GUI thread's busy time, and helper CPU idle time.
  - Not covered by `tests/perf`.
- **Fix sketch:** local changes.
  - Keep two or three reads in flight. The ports already return block numbers.
  - Downmix and compute block min/max over spans in one pass, vectorised. Use `std::minmax_element` per 256-sample run, with no modulo.
  - Move `appendFrames` work off the UI thread, onto the helper reader or a worker.
  - A deeper option: send PCM through shared memory or a temporary file the helper writes, so blocks are not copied through stdout.
- **Risk:** the `.w64` cache layout and the "error audio" fallback order must stay as they are. Blocks are appended in order. Low risk otherwise.
- **Rust:** later. It would go with the media helper protocol.

## AUDIO-7: spectrum sub-caches grow without a limit within an audio session

- **Where:**
  - `application/include/hikari/application/audio_spectrum.h:88-89` (`// MUST KILL: sub-caches grow to three times a call's need and are never freed`)
  - `application/audio_spectrum.cpp:227-232` (`m_slots.resize(neededsize * 3)`), `:270-271` (`slot.lines.resize(subcachelen * kSpectrumLineLength)`, never shrunk), `:217-225` (a change of `setOverlaps` drops the index but keeps the buffers)
- **What happens:**
  - The slot count follows the widest view seen: 3 × (visible sub-caches + threads).
  - Each slot's buffer follows the highest overlap count it has served: 16 × overlaps × 1024 floats.
  - Slots are reused LRU, but their buffers only ever grow. They are freed only when `newView()` resets `m_spectrum`, that is, when the audio closes or opens.
  - What the user sees: RSS climbs while zooming and scrolling with the spectrum on.
- **Evidence:**
  - Proven: the growth and that buffers are never freed.
  - Formula:
    - slots = 3 × (⌈overlaps × w × samples / 2048 / (16 × overlaps)⌉ + T) at the widest view, where T = `hardware_concurrency`;
    - bytes per used slot = 65 536 × overlaps_max (with overlaps ≤ 24, that is at most 1.5 MiB);
    - upper bound = slots × 1.5 MiB.
  - Worked example of the formula: w = 2000, 48 kHz, fully zoomed out (samples = 11 520, overlaps = 1) gives 704 sub-caches. With T = 16 that is 2160 slots, and an upper bound of about 3.2 GiB once enough slots have served overlaps 24.
  - Inferred: typical use reaches a small part of that bound. Measure it.
- **Impact:** medium. The bound is big, and the growth happens in normal zoom and scroll.
- **Measure:**
  - Spectrum on. Zoom fully out, then fully in, then scroll across a 24-minute file.
  - Log `cacheBytes()` and `cacheSlots()`, and watch the heaptrack peak.
  - Not covered by `tests/perf`. A `core_perf` case can drive `AudioSpectrum::render` directly.
- **Fix sketch:** a local change. Set a byte budget, for example 64 MiB. Evict LRU slots and release their `lines` when overlaps change. This moves into SpectrumTiles (AUDIO-1) if that lands.
- **Risk:**
  - Pixel output does not change. Only recompute cost changes.
  - `transformedLines()` tests may assert hit counts.
- **Rust:** later.

## AUDIO-8: `DisplayAudio`'s scratch buffer keeps its largest stereo read forever

- **Where:**
  - `application/include/hikari/application/audio_display.h:132` (`mutable std::vector<std::int16_t> m_frames;`)
  - `application/audio_display.cpp:446-447` (`m_frames.resize((last - first) * channels)` in `read`), `:391` (`scanStored`)
- **What happens:**
  - Every stereo `read()` resizes the shared scratch buffer to the size of the read, and it never shrinks.
  - The biggest reads are:
    - spectrum `fill` at zoom-out, which reads every missing sub-cache's range at once (`application/audio_spectrum.cpp:276-279`);
    - the raw waveform path (AUDIO-9);
    - Lua `FrequencyPeaks` over long ranges.
  - What the user sees: a high RSS that does not come down.
- **Evidence:**
  - Proven: the growth with no shrink.
  - Retained bytes = (largest single read in frames) × channels × 2. For example, a zoomed-out spectrum fill over 23 M frames of stereo keeps about 92 MB, on top of the caller's own 46 MB vector for the duration of the read.
- **Impact:** medium. It is hidden memory, and it lasts as long as the audio stays open.
- **Measure:** heaptrack peak and the retained size after one zoomed-out spectrum view of a 24-minute stereo file, then after scrolling back zoomed in.
- **Fix sketch:** a local change. Downmix in fixed chunks of, for example, 64 Ki frames, inside `read()`. The scratch buffer is then capped.
- **Risk:** none for output.
- **Rust:** later.

## AUDIO-9: blank or noise ("dummy") audio has no peak table, so every redraw reads w × samples raw values

- **Where:**
  - `application/audio_display.h:121` (`peaks()` returns null when `m_silence`)
  - `application/audio_display.cpp:519-546` (the raw path: `std::vector<std::int16_t> raw(w * samples); audio.read(...)`), `:325-334` and `:438-439` (noise hashes every sample)
- **What happens:**
  - With dummy audio, every waveform recompute allocates and scans w × samples values. Fully zoomed out at 44.1 kHz, samples = 10 584. At w = 2000 that is about 21 M samples, or about 42 MB allocated per recompute. The noise variant also runs a SplitMix hash for each of them.
  - A recompute happens whenever the column key changes: every scroll and zoom step.
  - What the user sees: scroll and zoom lag with dummy audio, which is common when timing without the real audio.
- **Evidence:**
  - Proven: the code path.
  - Bytes per recompute = w × samples × 2.
- **Impact:** medium. It runs per scroll step, but only with dummy audio.
- **Measure:** open dummy audio (blank and noise), zoom fully out, scroll 100 steps, and time `columns()`.
- **Fix sketch:** a local change. Silence gives flat columns directly. For noise, give the `DisplayAudio` a constant peak answer of full scale, or compute columns from the noise peaks of a 256 block.
- **Risk:** the noise waveform must keep the same columns as legacy. Check against today's `legacyWaveform` output.
- **Rust:** no.

## AUDIO-10: one lock serialises display reads, the player fill thread and the onset worker

- **Where:**
  - `application/audio_display.cpp:429-470` (`read` and `readFrames` hold `*m_lock` for the whole store read)
  - `application/audio_display.cpp:167-192` (`DiskStore::read`: `m_io` around `fseeko` and `fread` on one shared `FILE*`)
  - `backends/audio_box_player.cpp:507-533` (`fill()` runs under the player's `m_lock` and calls `audio->readFrames`)
  - `backends/audio_box_player.cpp:604-615` (`position()` takes `m_lock`; it is called from the 16 ms UI tick, `ui/audio_controller.cpp:1017-1022`)
- **What happens:**
  - A large render-thread read holds `DisplayAudio`'s lock across disk I/O. Examples are a spectrum fill or a raw waveform read.
  - Meanwhile, the fill thread blocks while holding the player lock. The UI tick then blocks on `position()`, `startPosition()` and `endPosition()`.
  - The fill thread keeps only `kAheadSeconds = 0.25` of audio ahead.
  - What the user sees:
    - possible dropouts when the spectrum is on and you scroll or zoom during playback, or on cold disk reads;
    - GUI hitches at the same moments.
- **Evidence:**
  - Proven: the lock chain.
  - Inferred: a dropout needs a read longer than 250 ms. That is plausible for a cold disk read of tens of MB (AUDIO-8 sizes), but it is not measured.
- **Impact:** medium. It can be heard.
- **Measure:**
  - Play a 24-minute file from the disk cache with the spectrum on, after dropping the page cache.
  - Zoom fully out during playback.
  - Count `paOutputUnderflow` flags (`CallbackTiming` carries the flag) and track the lock wait time.
  - Not covered.
- **Fix sketch:** local changes.
  - Use `pread` / `ReadFile` with an offset instead of a shared `FILE*` and `m_io`.
  - Take `m_lock` only to read `frames()` and the pending pieces, not during the disk read.
  - Have the player read outside its own lock: copy `m_next` and `m_end`, unlock, read, then relock.
  - Make `position()` lock-free with atomics for `m_base`, `m_started` and `m_baseConsumed`.
- **Risk:** threading. The `audio_box_player` tests (26) and the TSan job would show regressions.
- **Rust:** later.

## AUDIO-11: PortAudio re-initialises on the UI thread when a play must open the stream

- **Where:**
  - `backends/audio_box_player.cpp:126-150` (`openDevice`: `if (m_rescan || !m_deviceName.empty()) { const auto devices = out.devices(); ...}`)
  - `backends/portaudio_output.cpp:168-182` (`devices()`: `Pa_Terminate(); Pa_Initialize()`)
  - `backends/audio_box_player.cpp:166-174` (`playAudio` → `openOutput` on the caller's thread)
- **What happens:**
  - When a named output device is chosen, every stream open runs `Pa_Terminate`, then `Pa_Initialize`, then enumerates all devices. `out.close()` runs first, so `openStreams == 0`.
  - A stream open happens on the first play, after a sample-rate or channel change, after `reopenOutput()`, and when a clip in another format plays (calibration beeps, previews).
  - All of this runs on the GUI thread inside `play`.
  - What the user sees: a pause before sound on the first play, and sometimes later.
- **Evidence:**
  - Proven: the call chain and the thread.
  - Inferred: the length of the pause. Host APIs such as ALSA and WASAPI probe devices during `Pa_Initialize`. Measure it per platform.
- **Impact:** medium-low. It happens per stream open, not per play.
- **Measure:** time `AudioBoxPlayer::playAudio` from the hotkey to `output().start()`, with the default device and with a named device, on Linux (ALSA, PulseAudio, PipeWire) and on Windows WASAPI.
- **Fix sketch:** a local change.
  - Rescan only on `switchOutput()`, which a device-change notice triggers. Resolve the named device from the last enumeration.
  - Open the stream ahead of time when audio becomes Ready, off the GUI thread.
- **Risk:** behaviour on device hot-plug. ADR 0010 leaves device policy open. The `portaudio` tests (10) cover this.
- **Rust:** no. It stays on a thin C layer (#1311 Q794).

## AUDIO-12: vocal onsets waste half of each FFT and are computed twice

- **Where:**
  - `application/vocal_onsets.cpp:64-107` (per 10 ms hop: `data.fill(0.f)`, a Hann window, then `legacyFft(data.data())`, a 2048-point complex FFT on real input)
  - `ui/audio_controller.cpp:1583-1608` and `app/ai_karaoke.cpp:128-150` (two separate detections, each with its own cache: `m_onsetCache` and `AiKaraoke::Onsets`)
- **What happens:**
  - Onset detection runs one complex FFT per 10 ms over the whole file, on one thread. That is duration ÷ 10 ms FFTs, for example 144 000 for 24 minutes.
  - The imaginary half of the input is always zero.
  - The AI karaoke flow and the audio box's onset snap each run the full detection on the same `DisplayAudio`.
  - What the user sees: a longer "finding onsets" wait, and twice the CPU when both features are used.
- **Evidence:**
  - Proven: the per-hop complex FFT, the single thread and the two callers.
  - Inferred: a real FFT roughly halves the transform work. The function is not tied to legacy parity: its header has no parity note, and it is new code.
- **Impact:** low-medium. It runs once per file, in the background.
- **Measure:** time `detectVocalOnsets` on a 24-minute file. Add a `core_perf` case.
- **Fix sketch:**
  - Local: pack two real frames into one complex FFT, or use a real FFT. Split the blocks across a small pool.
  - Deeper: one **OnsetService** per `DisplayAudio`, which both callers ask, with one cache.
- **Risk:** the onset times must stay the same. Snapshot the onset lists of the fixtures before the change.
- **Rust:** yes. It is Qt-free, CPU-bound and new code. Its output is a `Vec<i32>` that can be checked exactly. It is a good pilot crate with a tiny cxx seam: `detect_vocal_onsets(&[i16] reader, rate, cancel) -> Option<Vec<i32>>`.

## AUDIO-13: Lua `FrequencyPeaks` builds a new spectrum per call (inferred to run on the UI thread)

- **Where:**
  - `application/automation_services.cpp:350-363`
  - `application/audio_spectrum.cpp:483-488` (`legacyFrequencyPeaks` constructs an `AudioSpectrum`), `:440-446` (a `fill` and a thread pool per 64 sub-caches)
- **What happens:**
  - Each call starts with an empty cache, sized to `hardware_concurrency`, and starts its own threads.
  - Scripts that call it once per line transform overlapping ranges again and again.
  - What the user sees: slow Aegisub scripts that use frequency peaks.
- **Evidence:**
  - Proven: a fresh spectrum per call.
  - Inferred: host services are answered on the GUI thread. The handler has no thread hop.
- **Impact:** low-medium. It affects only scripts that use this service.
- **Measure:** run a script that calls frequency peaks for 500 lines of a 24-minute file, and measure the total time and the GUI stall.
- **Fix sketch:** a local change. Keep one overlaps = 1 `AudioSpectrum` per `DisplayAudio` serial for these calls, with a byte budget. Answer from a worker and reply asynchronously.
- **Risk:** Lua API version 1. The reply format and the `unsigned long` platform behaviour (MUST KILL at `:410`) must not change.
- **Rust:** later, with the spectrum.

## AUDIO-14: the software-renderer path copies the full scene image on every cursor frame

- **Where:** `ui/audio_display_item.cpp:576-606`
- **What happens:**
  - The scene image is cached, but the cursor is drawn by:
    1. copying the cached image: `QImage image = m_sceneImage;` and then `QPainter painter(&image)`, which detaches into a deep copy;
    2. painting a second full-size transparent image for the cursor;
    3. compositing it;
    4. creating a new texture.
  - This happens per hover move, and 60 times a second during playback.
  - What the user sees: high CPU and lag on machines that use the software backend, such as VMs, RDP and broken GL.
- **Evidence:** proven. Bytes per frame ≈ 3 × w × h × 4 × dpr².
- **Impact:** low. Only the software backend is affected.
- **Measure:** run with `QT_QUICK_BACKEND=software`, play 10 s, and record GUI-thread CPU and frame time.
- **Fix sketch:** a local change. Draw the cursor as its own small `QSGImageNode`, or as a `QSGSimpleRectNode`, which the software backend supports, over the cached scene texture.
- **Risk:** low.
- **Rust:** no.

## AUDIO-15: the disk-cache writer can block the UI thread

- **Where:** `application/audio_display.cpp:145-166` (`append` waits on `m_drained` once `m_pendingBytes >= 64 MiB`), `:121-143` (the destructor waits for the drain)
- **What happens:**
  - `appendFrames` runs on the GUI thread (AUDIO-6). On a slow disk, `append` waits there until the writer catches up.
  - Closing audio right after loading also waits for the pending writes on the GUI thread.
  - What the user sees: freezes while loading or closing audio when the cache directory is on a slow or network drive.
- **Evidence:**
  - Proven: the waits run on the caller's thread.
  - Inferred: decoding is usually slower than the disk, so this is rare.
  - Memory: up to 64 MiB pending, plus one block.
- **Impact:** low.
- **Measure:** point the cache directory at a throttled mount (`dm-delay`, or a slow USB drive), open a 2-hour file, and measure the longest GUI-thread stall.
- **Fix sketch:** this comes with AUDIO-6's move of `appendFrames` off the GUI thread. Join in the destructor on a worker.
- **Risk:** low.
- **Rust:** no.

## AUDIO-16: the Kanji timer rebuilds its whole pairs list on every change, twice

- **Where:**
  - `app/kanji_timer_controller.cpp:297-319` (`pairs()` builds a `QVariantList`)
  - `app/include/hikari/app/kanji_timer_controller.h:37` (`NOTIFY changed`, shared with every other property)
  - `ui/KanjiTimerDialog.qml:203` (`model: dialog.timer.pairs`), `:854` (`dialog.timer.pairs.some(...)`)
  - `application/kanji_timer.cpp:1199-1203` (`derive()` runs `statusOf` on every pair; with suggest on, it re-parses both texts and runs `suggestGroups`, `:1242-1261`)
- **What happens:**
  - Each `changed` rebuilds the list for the ListView, which resets the model and re-creates the delegates. It is built again for the button's `enabled` binding.
  - Each `derive()` recomputes the proposals for every pair.
  - What the user sees: small lag per action in long karaoke scripts, and the list scroll may jump.
- **Evidence:** proven. The cost is O(pairs) per action, done twice, plus re-creating the delegates.
- **Impact:** low. Songs are usually short.
- **Measure:** run a 300-pair romaji/kanji script and time each Link and Accept action in the QML profiler.
- **Fix sketch:**
  - Local: give `pairs` its own NOTIFY. Expose a `canAcceptSuggested` bool. Use a list model with `dataChanged` on the row that changed.
  - Cache `statusOf` per pair key and text.
- **Risk:** low. `kanji_timer` has 69 tests.
- **Rust:** later, with the karaoke group (earlier audit, row "Karaoke").

## AUDIO-17: each window opens its own copy of the same audio

- **Where:** `app/include/hikari/app/application.h:1445-1453` (`WindowMedia` owns `audioHelper`, `audio` and `audioPlayer`)
- **What happens:**
  - Each window has its own media-helper process, `DisplayAudio`, peak table, spectrum cache and onset cache.
  - The same file open in two windows is decoded and held twice.
  - What the user sees: double RSS with "Load audio into RAM", plus double load time.
- **Evidence:** proven by ownership. Extra RAM per window = rate × channels × 2 × seconds (with the RAM cache), plus the peaks (rate × seconds ÷ 64 bytes), plus AUDIO-7.
- **Impact:** low. Few users open many windows.
- **Measure:** two windows with the same audio. Compare RSS and load time.
- **Fix sketch:** a deeper module. An application-wide `AudioLibrary` hands out `shared_ptr<const DisplayAudio>` keyed by (path, track, delay). `AudioBox` asks it instead of owning the load. AUDIO-5's per-tab reuse comes free with it.
- **Risk:** ADR 0025, which makes each window independent. Only the data would be shared. Views and players stay per window.
- **Rust:** no.

---

## Design: shallow modules and proposed seams

**AudioController plus AudioDisplayItem (the presenter seam is too shallow).**
- The interface is "give me all shapes", `scene(textWidth) -> std::vector<AudioShape>`. Callers cannot say what changed.
- So the caching is spread out: `m_columnsKey` and `m_spectrumKey` live in the controller, `m_drawnRevision` lives in the item, and the `textWidth` callbacks build `QFontMetrics` each time.
- **AudioDisplayLayers** (AUDIO-1, AUDIO-3) deepens this.
  - Interface: `layers(view, marks) -> {waveform, marks, karaoke, timescale, cursor}`. Each layer has its own revision. `waveform` is either columns or a list of spectrum tile keys.
  - The seam stays between `application/` (Qt-free) and `ui/`.
  - There are two adapters, the QSG presenter and the software presenter.
  - One place then owns the "what to rebuild" rule, which gives better locality. The spectrum tiling lives behind the same interface, which gives leverage.

**DisplayAudio (three readers, one lock).**
- The interface mixes storage, downmixing, peak building and thread safety. The scratch buffer is shared.
- A deeper **AudioSamples** module would:
  - read through `pread` with caller-owned chunked scratch;
  - be lock-free for completed stores;
  - carry the **PeakPyramid** (AUDIO-5), persisted beside the cache.
- `AudioBox` keeps the load state machine. The player, the spectrum, onsets and `audioPeaks` all read through one interface (AUDIO-8, AUDIO-10).

**Onset detection (two owners).**
- `AudioController` and `AiKaraoke` each own a thread, a cancel flag and a cache for the same job.
- An **OnsetService** keyed by `DisplayAudio` identity gives one cache and one worker. It is also a natural Rust seam (AUDIO-12).

**AudioLibrary (AUDIO-17).**
- It moves "which audio is loaded" out of `WindowMedia` and `TabMedia`.
- Tab switches and second windows then become lookups.

## Area map

| Module | Files | Coverage |
|---|---|---|
| `application/audio_box`, `audio_display`, `audio_spectrum`, `audio_playback`, `vocal_onsets` (with their headers) | 10 | read in full |
| `application/display_audio_port.h`, `audio_output.h`, `general_player.h`, `audio_devices.*` | 5 | read headers |
| `application/audio_timing`, `audio_karaoke`, `karaoke_tap` (with headers) | 6 | read the hot paths (mouse, `karaokeShapes`, `karaokeLabelMeasure`) |
| `application/kanji_timer` (with header) | 2 | read `derive`, `statusOf`, `view`, `workFor` |
| `application/karaoke_split`, `karaoke_syllables`, `karaoke_layout`, `karaoke_templates`, `karaoke_presets`, `timing_helpers`, `video_timing`, `playback_pipeline` (with headers) | 16 | skimmed (no audio-sample work; karaoke templates are in the earlier #1294 audit) |
| `application/automation_services.cpp` (FrequencyPeaks) | 1 | read that handler |
| `backends/audio_box_player`, `audio_output_engine`, `audio_ring`, `portaudio_output`, `qt_audio_devices` (with headers) | 10 | read in full |
| `backends/ffms_indexed_source` (display-audio part), `helper_host` (`readOutput`) | 2 | read those parts |
| `backends/transport_coordinator`, `qt_general_player`, `line_audition`, `karaoke_preview_runner` (with headers) | 8 | skimmed |
| `backends/directshow/directshow_player` | 2 | not read (optional Windows adapter; VIDEO area) |
| `helpers/media/media_helper.cpp` (`displayRead`) | 1 | skimmed |
| `ui/audio_controller`, `audio_display_item` (with headers) | 4 | read the hot paths in full |
| `ui/Main.qml` audio region (tap lane), `KanjiTimerDialog.qml` | 2 | read the relevant parts |
| `ui/AudioTapBar.qml`, `AudioOutputMenu.qml`, `AudioSliderRow.qml`, `TapCalibrationWindow.qml`, `TimingAssistantView.qml`, `TimingPostprocessorPanel.qml`, `KaraokeCheckDialog.qml`, `karaoke_report.*` | 9 | skimmed or not read (small dialogs with no per-frame work found) |
| `app/application_audio.cpp`, `application.cpp` (`refreshAudio`, audio wiring), `application_tabs.cpp` (`enterTabMedia`), `ai_karaoke.cpp`, `kanji_timer_controller.cpp` | 5 | read those parts |

**Only skimmed:**
- `qt_general_player.cpp`, `transport_coordinator.cpp`, `directshow_player.cpp` (general playback; they belong to VIDEO);
- `line_audition.cpp` (only its tests use it; it looks unused in the app);
- `karaoke_preview_runner.cpp`;
- `media_helper.cpp` outside `displayRead`;
- the timing-tool QML panels.

## Top 5

1. **AUDIO-1:** the spectrum is re-rendered and re-uploaded whole on every scroll, zoom and redraw, in the sync phase.
2. **AUDIO-2:** tap mode rebuilds every tap-lane delegate, each with a JS `Canvas`, 60 times a second.
3. **AUDIO-3:** each revision rebuilds the whole audio scene graph and lays out all its text again.
4. **AUDIO-4:** every editor keystroke walks all Lines (with a `std::set`) and forces an audio reselect and full redraw.
5. **AUDIO-5:** reopening audio rescans the whole file for peaks, and tab switches reopen it, so the waveform waits each time.

## Rust verdict for the area

- **Pays off now as a pilot:**
  - `vocal_onsets` (AUDIO-12). It is Qt-free, CPU-bound and new code, and its `Vec<i32>` output can be checked exactly. The seam is one cxx function over a sample-reader callback and a cancel flag.
  - The speed win comes from the real FFT and threading, not from Rust.
- **Later, with a byte oracle:**
  - **`audio_spectrum`.** The FFT magnitudes and the BGRA output must match legacy bit for bit (the `fp_contract` off note and the float/double MUST KILL). Rust can match because it does not contract floats. Keep its own Danielson–Lanczos code, not `rustfft`, unless the owner drops legacy pixel parity.
  - **PeakPyramid / `WaveformPeaks`.** It writes bytes that can be checked.
  - **`kanji_timer`** and the karaoke group. They are Qt-free text work. Move them with the karaoke row of the earlier audit, with their 69 tests.
- **No:**
  - `AudioDisplayItem`, the controllers and the QML. They are Qt-bound, and the cost is in how they use Qt.
  - `AudioBoxPlayer` and PortAudio. They are real-time, use SoundTouch, and stay on a thin C layer per #1311 Q794.
- **Overall:** every high-impact finding in this area is caching, threading or Qt-usage work, so it should be fixed in place first. Moving code to Rust removes none of these costs.
