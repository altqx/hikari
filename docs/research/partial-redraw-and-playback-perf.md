# Partial Redraw and Playback Performance: Research & Wave 2 Plan (#2690)

Checked on 2026-12-25 against `altqx/hikari` `main` (`b014e6fada` / `v0.1.0-beta.8`), `altqx/gpui` `v0.3.0-hikari.26` (`a7407dd71fa48f9dc51c2b065a1e4e1f07f1194d`), `altqx/gpui-kit` `v0.13.0-hikari.10` (`9eb75e8ad76e659ca2f15b96554260e0625dcc32`), `altqx/libass` (`bc5e380476e7bdde95479a56aecb88eb70f7e106`), `FFmpeg` `n7.1.2`, and direct `libnvcuvid.so.1` hardware queries on `sapphire` (NVIDIA GeForce GTX 1070 Ti, driver `580.196.11`).

How to read this document:
- Every factual claim cites a primary source (local repo `file:line`, pinned dependency source `file:line`, upstream FFmpeg `n7.1.2` source, or direct hardware probe).
- Lines marked *inference* or *estimate* are engineering reasoning derived from those measurements.

---

## Executive Summary & Target Rows

Issue [#2690](https://github.com/altqx/hikari/issues/2690) targets the six remaining beta.8 exceptions in [`docs/rewrite/perf-exceptions.toml`](../rewrite/perf-exceptions.toml) where per-frame **whole-tree processor time** (`utime + stime` across all process threads, measured in [`docs/rewrite/perf.md`](../rewrite/perf.md) on Linux / GTX 1070 Ti) still exceeds `qt-final`:

| Workload (`perf-exceptions.toml`) | `qt-final` | `beta.8` (Rust) | 2× Floor | Primary Bottlenecks (Verified) |
|---|---:|---:|---:|---|
| `blackbox.video.playback.1080p` (heavy subs, MPEG-4) | 8.81 ms | **14.52 ms** | ≤ 4.41 ms | ~8 ms subtitle render + 2× 8.3 MiB RGBA8 copy/upload + rayon spin; ~4.5 ms whole-window GPUI redraw; ~2 ms software MPEG-4 decode |
| `blackbox.video.playback.1080p` (1 plain line, H.264) | 2.86 ms | **3.06 ms** | ≤ 1.43 ms | Whole-window GPUI redraw on every video frame (Grid, Audio, Editor, Chrome, StatusBar all uncached) |
| `blackbox.audio.waveform_scroll_zoom` | 1.68 ms | **2.25 ms** | ≤ 0.84 ms | Whole-window GPUI redraw + per-frame timescale text shaping + uncached audio chrome |
| `blackbox.audio.spectrum_render` | 1.33 ms | **1.96 ms** | ≤ 0.67 ms | Whole-window GPUI redraw + uncached audio chrome / timescale text shaping |
| `blackbox.audio.scrub` (drag in waveform) | 1.09 ms | **1.92 ms** | ≤ 0.55 ms | Whole-window GPUI redraw + full `legacy_waveform` recomputation and chrome rebuild on pointer drag |
| `blackbox.grid.scroll.50k` | 1.85 ms | **2.06 ms** | ≤ 0.93 ms | Whole-window GPUI redraw (~0.85 ms Grid paint itself per `ui.grid_paint.50k_lines.1280x720`; ~1.2 ms is sibling panels & shell chrome) |

### Three Key Findings

1. **GPUI already has retained view caching (`AnyView::cached` / `Entity::cached`), and `hikari` never turns it on.** `altqx/gpui` (`gpui-0.3.0/src/view.rs:43,231,483-653`) already skips `render`, Taffy `request_layout`, `prepaint`, and `paint` for cached views and replays their hitboxes, dispatch tree, line layouts, a11y nodes, and `Scene` commands (`window.rs:4925-5050`). Only one unit test in `src/webview-panel/src/view.rs:1393-1395` calls `.cached(...)`. Turning it on across dock panels, `WindowChrome`, and `StatusBar` requires closing one soundness gap in `altqx/gpui` (non-view entity notifications in `mark_view_dirty`) plus removing a `window.refresh()` leak in `VideoStageElement`. A follow-up `Scene::replay` fast path in `altqx/gpui` can eliminate `BoundsTree::insert` overhead for clipped cached panels if replay cost remains measurable.
2. **GTX 1070 Ti NVDEC natively supports 1080p MPEG-4 Part 2 (8,160 MBs ≤ 8,192 `nMaxMBCount`), and FFmpeg 7.1.2 already compiles `mpeg4_nvdec` on Linux.** MPEG-4 is excluded solely by `output_is_defined` (`src/ffms2/playback_c.c:53-57`) because ISO/IEC 14496-2 allows IEEE 1180 IDCT rounding tolerance rather than bit-exact integer transforms. Enabling `AV_CODEC_ID_MPEG4` on `HK_PLAYBACK_NVDEC` (playback only; paused/step decode stays FFMS2) with GMC/data-partitioning guards and a frame-by-frame GTX 1070 Ti comparison suite removes the ~2 ms software decode cost on `slowseek.mkv`.
3. **The ~8 ms subtitle processor time on 1080p heavy scripts is dominated by three avoidable costs outside libass rasterization:**
   - **16.6 MiB/frame redundant RGBA8 copies:** `overlay_to_gpui` (`src/app/src/video_source.rs:635,643`) copies the full 8.29 MiB 1080p buffer (`pool.take_copy`) and hardcodes `dirty_rect: None`, forcing `wgpu_renderer` (`wgpu_renderer.rs:2427,2266`) to copy another 8.29 MiB through `queue.write_texture`.
   - **Rayon 6-thread busy-spin CPU multiplication:** `blackbox-video-playback.py:124-140` sums `utime + stime` across all threads; `overlay_pool()` (`src/libass/src/blend.rs:1126-1143`) wakes 5 rayon workers up to 3 times per 24 fps frame (`flush_events`, `flush_clips`, `clear_and_blend_bands`), burning multi-core CPU ticks even though serial `ass_render_frame` on 1080p `heavyScript` is only 0.83 ms p50 (`altqx/libass` README `bc5e3804`).
   - **Unused GPU R8 Atlas (`ass_frame_pack_atlas`) & missing `repaint_changes` in `render_into`:** `altqx/libass` and `src/libass` already ship `ass_frame_pack_atlas` (`src/libass/src/renderer.rs:1128-1350`), but live playback uses `render_into` (`renderer.rs:994-1124`), which clears one giant union rect (~95% of 1080p) and re-blends all 48+ events—including the 24 static `Dialogue: 1` vector drawings in `heavyScript`—every frame.

---

## Workstream 1: Panel-Level Retained Drawing / Partial Redraw (`altqx/gpui` + `hikari`)

### 1.1 Exact Current GPUI Architecture (`altqx/gpui` `v0.3.0-hikari.26`, `a7407dd`)

Every frame in `Window::draw` (`gpui-0.3.0/src/window.rs:4306-4475`) executes four phases:

1. **Invalidation (`window.rs:4321,4500-4507`):** `invalidate_entities()` drains `invalidator.dirty_views` and calls `mark_view_dirty(entity)` (`window.rs:2925-2936`), which walks `rendered_frame.dispatch_tree.view_path_reversed(entity)` (`key_dispatch.rs:588-596`), inserting `entity` and its ancestor views into `self.dirty_views`.
2. **Root layout + prepaint (`window.rs:4595-4665`):** `root_element.request_layout` -> Taffy layout -> `root_element.prepaint_as_root` -> `prepaint_deferred_draws` -> hit test.
3. **Paint (`window.rs:4640-4655`):** `root_element.paint` -> `paint_deferred_draws`. Primitives are inserted into `next_frame.scene` (`scene.rs:197-223`), which queries `BoundsTree` (`bounds_tree.rs:76-92`) for z-order and appends to `paint_operations`. `Scene::finish()` (`scene.rs:270-303`) sorts each primitive vector in place by `(order, texture_id)`.
4. **GPU upload & draw (`window.rs:4510-4526`):**
   - **wgpu (`gpui_renderer_wgpu-0.3.0/src/wgpu_renderer.rs:1767-1940`):** `write_instances` writes all scene primitives into the GPU instance storage buffer/texture (`wgpu_renderer.rs:1977-2016`), `prepare_video_frames` updates video/subtitle textures, and `main_pass` clears the full swapchain texture (`LoadOp::Clear`) and draws all `scene.batches()`.
   - **D3D11 (`gpui_renderer_d3d11-0.3.0/src/directx_renderer.rs:418-452`):** identical full-frame `pre_draw` clear, `upload_scene_buffers`, `prepare_video_frames`, and full-scene batch draw.

#### Built-in View Caching Already Present in `altqx/gpui`

`gpui-0.3.0/src/view.rs` already implements retained subtree caching for any entity-backed view:

- **Public entrypoints:** `AnyView::cached(self, style: StyleRefinement)` (`view.rs:43-45`) and `Entity<T>::cached(self, style: StyleRefinement)` (`view.rs:231-233`).
- **`request_layout_view` (`view.rs:483-506`):** When `cached_style` is `Some(style)` (and inspector picking is off), GPUI **does not call `view.render()`** and creates a single Taffy leaf node from `style` (avoiding the entire subtree's element construction and Taffy layout).
- **`prepaint_view` (`view.rs:519-592`):** Checks `ViewElementCacheKey { bounds, content_mask, text_style, opacity }` (`view.rs:307-312`), `!window.dirty_views.contains(&entity_id)`, and `!window.refreshing`.
  - **Cache hit:** Skips `render()`, `layout_as_root()`, and `prepaint_at()`. Calls `window.reuse_prepaint(element_state.prepaint_range)` (`window.rs:4925-4982`), copying hitboxes, tooltip requests, `accessed_element_states`, text line layouts, `DispatchTree` subtree (with focus preservation), a11y nodes, and `deferred_draws`, and restores `cx.entities.extend_accessed(element_state.accessed_entities)` (`view.rs:554-555`).
  - **Cache miss:** Runs `render`, `layout_as_root(bounds.size)`, and `prepaint_at(bounds.origin)` inside `cx.detect_accessed_entities`, storing the new `prepaint_range` and `accessed_entities`.
- **`paint_view` (`view.rs:607-653`):**
  - **Cache hit (`element.is_none()`):** Calls `window.reuse_paint(element_state.paint_range)` (`window.rs:4997-5050`), copying `cursor_styles`, `input_handlers`, `mouse_listeners`, `accessed_element_states`, `tab_stops`, `line_layout`, `a11y_action_listeners`, `painted_images`, and calling `next_frame.scene.replay(scene_range, &rendered_frame.scene)` (`scene.rs:251-268`).

#### Why `hikari` Currently Redraws the Whole Window Every Frame

| Layer | File:Line | Current Behavior |
|---|---|---|
| Root shell | `src/app/src/main.rs:1464-1501` (`ShellWindow::render`) | Embeds `self.chrome`, `self.dock`, `self.status_bar`, and overlay hosts uncached |
| Dock workspace | `src/dock/src/workspace.rs:2136-2342` (`DockWorkspace::render`) | Renders left/right sidebars and `self.dock_area` uncached |
| Dock tab groups | `src/dock/src/chrome.rs:342-349` -> `gpui-kit/crates/base/src/dock/tab_group.rs:744-749,936-944` | `AccessibleTabGroupRenderer::render_active_panel` returns bare `panel.into_any_element()`, never `.cached(...)` |
| Grid panel | `src/panel-grid/src/view.rs:5227-5241` (`GridPanelView::render`) | Embeds `self.grid.clone()` uncached |
| Only existing `.cached` call | `src/webview-panel/src/view.rs:1393-1395` | Used solely inside a `#[cfg(test)]` harness |

Because `mark_view_dirty` marks the notified panel and its ancestor chain (`TabGroup` -> `DockArea` -> `DockWorkspace` -> `ShellWindow`), notifying `VideoPanelView` (24 Hz during playback), `AudioPanelView` (60 Hz during scrub/zoom/spectrum scroll), or `GridView` (60 Hz during wheel scroll) forces `ShellWindow` -> `DockWorkspace` -> `DockArea` to re-render, which unconditionally re-renders, re-lays out, re-prepaints, and re-paints **every sibling panel and chrome bar** in the window.

### 1.2 Invalidation Audit & Soundness Requirements

Primary-source verification of how GPUI events interact with `AnyView::cached`:

| Trigger | GPUI Mechanism | Cache Behavior | Action Needed |
|---|---|---|---|
| Panel own `cx.notify()` | `App::notify` (`app.rs:3577`) -> `mark_view_dirty` (`window.rs:2925`) | Marks only that panel + ancestors dirty; **sibling cached views stay warm** | None (desired) |
| `window.request_animation_frame()` | Calls `cx.notify(self.current_view())` (`window.rs:3471-3474`) | Marks only calling view + ancestors dirty | None (desired) |
| `.hover(...)` state change | Calls `cx.notify(current_view)` (`elements/div.rs:3006-3009`) | Marks only hovered view dirty | None (desired) |
| Mouse move / drag / wheel | `dispatch_event` (`window.rs:6765-6935`), `dispatch_mouse_event` (`window.rs:7127-7183`) | Does **not** call `window.refresh()` (except Keyboard↔Mouse modality flip at L6795 or active GPUI drag-and-drop at L7167) | None (desired) |
| Window resize / splitter drag / clip change | `ViewElementCacheKey` (`view.rs:307-312`) checks `bounds`, `content_mask`, `text_style`, `opacity` | Automatically misses cache on geometry/mask/style change | None (desired) |
| Focus change (`window.focus`) | `Window::focus` (`window.rs:3126-3140`) returns early if unchanged; otherwise calls `self.refresh()` (`refreshing = true`) | Automatically redraws focus rings & panel focus marks; no-op when already focused (e.g., `src/audio-panel/src/view/mouse.rs:229`) | None (desired) |
| Theme change | `set_active_theme` -> `apply_to_gpui` (`src/shell/src/theme_bridge.rs:28-30`) calls `cx.refresh()` (`app.rs:2675-2682`) | Sets `window.refreshing = true` on all windows; busts all cached views | None (desired) |
| **Non-view `Entity<T>` notified (`cx.notify(data_entity)`)** | **GAP:** `mark_view_dirty` (`window.rs:2925-2936`) calls `dispatch_tree.view_path_reversed(entity_id)` (`key_dispatch.rs:588-596`), which returns **empty** for non-view entities! | **BUG RISK:** If a cached view reads a data entity (e.g., `SettingsEntity`, `I18nEntity`, `MediaSessionEntity`, `DocumentSessionEntity`) without its own `cx.observe` -> `cx.notify()`, the window redraws but the cached view stays stale! | **Fix in `altqx/gpui`:** retain `dirty_entities: FxHashSet<EntityId>` alongside `dirty_views` in `Window`, and miss cache in `prepaint_view` if `element_state.accessed_entities` intersects `window.dirty_entities` |
| **Global mutation (`cx.set_global` / `cx.update_global`)** | `App::set_global` (`app.rs:2973-2977`) only notifies `cx.observe_global` subscribers, NOT `window.refreshing` | Views reading globals without `observe_global` could stay stale | Audit cached views (`WindowChrome`, `StatusBarHost`, `GridPanelView`, `AudioPanelView`, `VideoPanelView`, `EditorPanel`) to ensure every read global (`PlayingWindow`, `ShownLines`, `VideoOverlayRegistry`, `HikariTheme`, `SettingsHandle`) is observed or refreshes |
| **`VideoStageElement` `window.refresh()` leak** | `src/panel-video/src/stage.rs:495`: `if level_stale { window.on_next_frame(\|window, _\| window.refresh()); }` | Busts **every** cached view in the window when zoom readout updates | Replace with `view.update(cx, \|_, cx\| cx.notify())` targeting only `VideoPanelView` |

#### Exact `altqx/gpui` Seam for Sound Non-View Entity Invalidation (~25 lines)

In `gpui-0.3.0/src/window.rs` and `gpui-0.3.0/src/view.rs`:
1. Add `pub(crate) dirty_entities: FxHashSet<EntityId>` to `Window` (cleared alongside `self.dirty_views.clear()` at `window.rs:4374`).
2. In `Window::invalidate_entities` (`window.rs:4500-4507`), insert every drained `entity` into `self.dirty_entities` before calling `self.mark_view_dirty(entity)`.
3. In `prepaint_view` (`view.rs:544-552`), add one condition to the cache-hit guard:
   ```rust
   && !element_state
       .accessed_entities
       .iter()
       .any(|id| window.dirty_entities.contains(id))
   ```
4. Notice why this also does **not** cause false invalidations across unrelated panels: `VideoPanelView::poll_vsync_now` (`src/panel-video/src/view.rs:2159-2222`) only calls `cx.notify()` on `VideoPanelView` itself (not on `MediaSessionEntity` or `DocumentSessionEntity`), `GridView::on_scroll` (`src/panel-grid/src/view.rs:2463-2471`) only notifies `GridView`, and `AudioPanelView::on_wheel` / `handle_canvas_mouse` (`src/audio-panel/src/view/mouse.rs:146`) only notifies `AudioPanelView`.

### 1.3 Exact `hikari` Seam for Panel & Chrome Caching

1. **Dock panels (`src/dock/src/chrome.rs:342-349`):**
   `TabGroup::render` (`gpui-kit/crates/base/src/dock/tab_group.rs:711-753`) already places `render_active_panel(...)` inside a flex column with `.flex_1().min_h(px(0.)).overflow_hidden()`. Overriding `AccessibleTabGroupRenderer::render_active_panel` in `src/dock/src/chrome.rs:342-349` to wrap `panel` with:
   ```rust
   let mut style = gpui::StyleRefinement::default();
   style.size.width = Some(gpui::relative(1.0).into());
   style.size.height = Some(gpui::relative(1.0).into());
   style.flex_grow = Some(1.0);
   style.min_size.height = Some(gpui::px(0.0).into());
   panel.cached(style).into_any_element()
   ```
   caches **every docked panel** (Grid, Audio, Video, Editor, Reference, Explorer, Chapters, etc.) at a single seam, with zero changes required in `altqx/gpui-kit`!
   *(Also wrap sidebar active panel content in `src/dock/src/sidebars.rs` and floating panel bodies in `src/dock/src/floating.rs` with the same helper.)*
2. **Shell chrome & status bar (`src/app/src/main.rs:1482-1485`):**
   - `WindowChrome` (`self.chrome`) has fixed height (menu bar + tab bar + toolbar) and `w_full()`: cache it via `self.chrome.clone().cached(chrome_style)` (or expose a `cached_height(cx)` helper so the style gives definite bounds).
   - `StatusBarHost` (`self.status_bar`) already has explicit `status_bar_height(cx)` (`src/shell/src/status_bar.rs:1338,1665`): cache it with `w_full().h(px(status_bar_height(cx)))`.
3. **Panel-internal hot-path wins (for Audio drag / zoom / spectrum & Video playback):**
   - **`AudioPanelView` (`src/audio-panel/src/view.rs:2002-2340`):**
     - **Cache `WaveformColumns`:** `legacy_waveform(...)` (`view.rs:2102`) currently recomputes every column on every frame, including pointer drag (`blackbox.audio.scrub`) where only `selection_start_ms`, `selection_end_ms`, or `pointer_line_x` moved! Keying a cached `WaveformColumns` by `(audio_generation, position_sample, width, height, samples, scale)` skips waveform peak extraction completely during drag-scrub.
     - **Cache timescale & label `ShapedLine`s (`src/audio-panel/src/paint.rs:101-162`):** `audio_text_width` shapes every timescale label via `text_system.shape_line` during `audio_scene()`, and then `paint_text` shapes the exact same string a second time (and a third time in black for `shape.outlined`). Caching shaped labels by `(font_role, text, color_rgba, scale_factor)` eliminates redundant HarfBuzz/cosmic-text shaping on zoom/scroll/drag.
     - **Split static audio chrome from canvas:** Wrap `render_button_row`, `render_slider_column`, and `render_scroll_track` in a cached child view (or invalidate only when audio state / slider / toggle flags change), so dragging/zooming only re-paints the audio canvas.
   - **`VideoPanelView` (`src/panel-video/src/view.rs:2949-3011`):**
     - Split `VideoStageElement` (`stage_slot`) and transport controls (`controls`) so video frames during playback don't rebuild the tool rail (`tool_chrome`), menu closures, and static transport buttons; replace `stage.rs:495` `window.refresh()` with `view.update(cx, |_, cx| cx.notify())`.

### 1.4 Second-Stage Optimization: `Scene::replay` & GPU Upload Cost (If Needed After Phase 1)

Even on a 100% `AnyView::cached` hit, `Window::reuse_paint` calls `Scene::replay` (`gpui-0.3.0/src/scene.rs:251-268`), which currently:
1. Clones every `Primitive` in the cached view's `paint_operations` slice;
2. Re-runs `BoundsTree::insert` (`bounds_tree.rs`) for every single quad and glyph sprite (~2,000–3,000 primitives for a 50k-line Grid view);
3. Runs `Scene::finish()` (`scene.rs:270-303`) to sort all primitives across the entire window;
4. Uploads all window instances in `wgpu_renderer::write_instances` (`wgpu_renderer.rs:1977-2016`) and clears/redraws the full swapchain target (`wgpu_renderer.rs:1821-1934`).

*Estimate:* Full-window `render` + Taffy layout + `prepaint` + text shaping + `paint` is the dominant share (~70–85%) of the 2.0–4.5 ms GPUI frame cost; `Scene::replay` (`BoundsTree::insert` × ~2,500) + `Scene::finish` is likely ~0.2–0.5 ms, and GPU instance upload + command encoding for ~3,000 primitives (~250 KiB) is ~0.15–0.35 ms.

If post-Phase-1 measurements on `blackbox.grid.scroll.50k`, `blackbox.audio.*`, or `blackbox.video.playback.1080p` (plain H.264) still show CPU time in `Scene::replay` / `Scene::finish`, the lowest-risk `altqx/gpui` optimization is **clipped sub-scene order-offset replay**:
- Because a cached dock panel is clipped to its `content_mask` (disjoint from sibling panels; popovers/tooltips use `deferred(...)` and run outside `paint_range`), `Scene` can record a compact `ClippedRegion { bounds, order_span, quads_range, sprites_range, ... }` during `paint_view` when the panel has no unclipped overflow.
- On `reuse_paint`, instead of re-inserting 2,500 individual primitives into `BoundsTree`, `Scene::replay_region` executes **1** `BoundsTree::insert(region.bounds, max_kind, min_shared)` to allocate a contiguous `[base_order .. base_order + order_span]` block, and copies each primitive vec slice directly with `order += delta` — turning O(N log N) R-tree + sort work into a linear `memcpy` + integer add.
- True GPU offscreen-texture panel caching (rendering each panel into a persistent `wgpu::Texture` / `ID3D11Texture2D` and blitting unchanged panels) is **not recommended for Wave 2** unless `wgpu_renderer::record_frame` CPU profiling proves instance upload/draw exceeds ~0.3 ms: it multiplies VRAM (1920×1080×4 × N panels), breaks subpixel text blending against translucent backgrounds, and requires dual-backend changes in both `gpui_renderer_wgpu` and `gpui_renderer_d3d11`.

---

## Workstream 2: Hardware MPEG-4 (NVDEC) Decoding in `src/ffms2`

### 2.1 Why MPEG-4 Is Currently Excluded & Build Status

1. **Explicit allowlist gate (`src/ffms2/playback_c.c:53-57`):**
   ```c
   /* Only codecs whose standard defines every output bit: any decoder then shows the same picture as FFMS2. */
   static int output_is_defined(enum AVCodecID id)
   {
       return id == AV_CODEC_ID_H264 || id == AV_CODEC_ID_HEVC || id == AV_CODEC_ID_VP9 || id == AV_CODEC_ID_AV1;
   }
   ```
   `open_codec` (`playback_c.c:106-109`) rejects `AV_CODEC_ID_MPEG4` immediately with `"its codec does not define the exact picture"`, forcing `PlayingDecoder` (`src/ffms2/src/playing.rs:195-213`) to fall back to software `Ffms2VideoDecoder` for `slowseek.mkv` (which is encoded with `-c:v mpeg4`, `src/media-protocol/tests/media_fixtures/ffmpeg.rs:516`).
2. **FFmpeg 7.1.2 build already includes `mpeg4_nvdec` on Linux:**
   - `vcpkg.json:19-26,48-51` builds `ffmpeg` `7.1.2` (port-version 5) with features `nvcodec` and `vaapi` on Linux (added in commit `4ed400d168`).
   - In `FFmpeg` `n7.1.2`, `libavcodec/mpeg4videodec.c:3854-3868` registers `HWACCEL_NVDEC(mpeg4)` (`ff_mpeg4_nvdec_hwaccel` in `libavcodec/nvdec_mpeg4.c:106-118`) and `libavcodec/h263dec.c:51-86` offers `AV_PIX_FMT_CUDA` for `AV_CODEC_ID_MPEG4`.
   - **Platform asymmetry:** `vcpkg.json` only enables `nvcodec` on Linux, and FFmpeg `n7.1.2` has **no** `mpeg4_d3d11va` hwaccel (`mpeg4videodec.c:3854-3868` lists only NVDEC, VAAPI, VDPAU, VideoToolbox). Therefore Wave 2 should enable `AV_CODEC_ID_MPEG4` specifically for `HK_PLAYBACK_NVDEC` (matching #2690).

### 2.2 GTX 1070 Ti Hardware Probe & MPEG-4 Edge-Case Analysis

Direct query against `libnvcuvid.so.1` (`cuvidGetDecoderCaps`, `cudaVideoCodec_MPEG4`, `cudaVideoChromaFormat_420`, `nBitDepthMinus8 = 0`) on `sapphire` (NVIDIA GeForce GTX 1070 Ti, driver `580.196.11`):

```text
MPEG4: rc=0 supported=1 nvdecs=1 min=48x16 max=2048x2048 maxMB=8192 (1080p needs 8160 MBs) outMask=0x1
H264:  rc=0 supported=1 nvdecs=1 min=48x16 max=4096x4096 maxMB=65536 (1080p needs 8160 MBs) outMask=0x1
```

Key hardware and FFmpeg `n7.1.2` (`nvdec_mpeg4.c`, `nvdec.c`, `h263dec.c`) constraints:

| Feature / Constraint | Behavior in FFmpeg `n7.1.2` + NVDEC | Required Guard in `hikari` |
|---|---|---|
| **Resolution & MB limit** | `nMinWidth=48, nMinHeight=16`, `nMaxWidth=2048, nMaxHeight=2048`, **`nMaxMBCount=8192`**. 1920×1080 = `120 × 68` = **8,160 MBs ≤ 8,192** (supported!). 2048×1088 = 8,704 MBs (rejected). `nvdec_test_capabilities` (`nvdec.c:106-140`) enforces all of these automatically and fails `avcodec_open2` / first decode cleanly. | None beyond existing `hk_playback_next` fallback to FFMS2 (`playing.rs:208`). |
| **Output pixel format** | `outMask=0x1` -> `AV_PIX_FMT_NV12` (`HK_MEDIA_PIX_NV12`), already handled by `hk_playback_copy` (`playback_c.c:205`) and `WindowMemory` lent Vulkan staging uploads (`src/app/src/picture_memory.rs:62`). | None. |
| **IDCT rounding tolerance** | ISO/IEC 14496-2 (Annex A / IEEE 1180) does not mandate bit-exact integer IDCT; NVDEC and FFmpeg software `mpeg4` may differ by ±1–2 LSB per sample (and accumulate minor drift across long GOPs). | **Playback only** (`PlayingDecoder::decode_playing_frame`); paused/stepped/exported frames remain exact FFMS2 (`PlayingDecoder::decode_frame`, `playing.rs:189`). Gate enabling on the GTX 1070 Ti frame-by-frame test below. |
| **GMC / Sprite (`vol_sprite_usage`, S-VOP)** | `nvdec_mpeg4.c:83-84` sets `gmc_enabled = (pict_type == AV_PICTURE_TYPE_S && vol_sprite_usage == GMC_SPRITE)` without checking `num_sprite_warping_points`. NVDEC does not support 2/3-warp-point Xvid GMC or `STATIC_SPRITE`—those can decode with visual corruption instead of returning an error. | Inspect or reject S-VOP / GMC streams in `playback_c.c` (or scan VOL header / reject if `codec_tag` / bitstream signals sprite usage > 1 warp point) before accepting NVDEC, falling back to FFMS2. |
| **Packed B-frames (`divx_packed`)** | `nvdec_mpeg4.c:72` sets `divx_flags = s->divx_packed ? 5 : 0`. AVI/MKV streams with packed B-frames can emit duplicate/missing PTS or N-VOPs. | `DecodeAhead` (`src/ffms2/src/ahead.rs:344-348`) already enforces strict `stamps.frame_of(pts) == last + 1` and falls back to FFMS2 (`Stop::UnknownTimestamp` / `Stop::MissingPicture`). Add a packed-B-frame test clip to verify clean behavior. |
| **Studio Profile (>8-bit, 4:2:2/4:4:4)** | `h263dec.c:71-74` refuses hwaccel when `bits_per_raw_sample > 8`. | `hk_playback_next` (`playback_c.c:236`) detects `frame->format != playback->hardware` and falls back to FFMS2. |
| **Data Partitioning (`data_partitioning`) & Quarterpel (`quarter_sample`)** | `nvdec_mpeg4.c:70` forwards `quarter_sample`; Data Partitioning is unsupported by NVDEC. | Include `qpel` and `data_partitioned` clips in the comparison test; reject Data Partitioning if NVDEC misdecodes instead of returning error. |

### 2.3 Exact Frame-by-Frame Comparison Test Design (Required Before Enabling)

Extend `tests/fixtures/playback/make-fixtures.sh` and `src/ffms2/tests/video_decode.rs` (`mod playing`, L455-525):

1. **Fixtures to add** (small synthetic clips with `testsrc2` + `luma_barcode` or `sweep` so CI remains fast, plus one 1080p clip generated at test time or via `slowseek.mkv`):
   - `mpeg4-simple.mkv`: `-c:v mpeg4 -bf 0 -g 24 -pix_fmt yuv420p` (Simple Profile)
   - `mpeg4-bframes.mkv`: `-c:v mpeg4 -bf 2 -g 24 -pix_fmt yuv420p` (ASP with B-frames, matching `slowseek.mkv` encoding in `src/media-protocol/tests/media_fixtures/ffmpeg.rs:516`)
   - `mpeg4-qpel.mkv`: `-c:v mpeg4 -flags +qpel -bf 2 -g 24 -pix_fmt yuv420p`
   - `mpeg4-1080p.mkv` (or generated in temp dir / `slowseek.mkv` when present): 1920×1080 `-c:v mpeg4 -bf 2 -g 250` (exercises the 8,160 / 8,192 MB limit and long GOP IDCT drift!)
   - `mpeg4-packed-b.avi` (optional negative/fallback check): packed B-frames (`-vtag DIVX` / `mpeg4_unpack_bframes` inverse) verifying either identical frame numbers or clean `Stop::UnknownTimestamp`/`MissingPicture` fallback to FFMS2.
2. **Comparison assertions in `src/ffms2/tests/video_decode.rs`:**
   - Keep `playback_shows_the_same_picture_as_ffms2_for_every_frame_number` (`video_decode.rs:455`) **strictly bit-exact** (`samples(&shown) == samples(&expected)`) for H.264, HEVC, VP9, and AV1.
   - Add a dedicated `mpeg4_nvdec_matches_ffms2_frame_by_frame` test run under `HIKARI_TEST_PLAYBACK=hardware` on `sapphire` (GTX 1070 Ti):
     - Decode across `[0, 21, count - 5, 5]` (matching the existing seek pattern) AND full sequential pass of a 250-frame GOP.
     - Assert **exact frame index & PTS match** (`shown.pts_us == expected.pts_us`), zero missing/out-of-order frames, and lent GPU memory (`FrameStorage::Lent`).
     - Compute per-plane (`Y`, `U`, `V`) `max_abs_diff`, `mean_abs_diff`, and `PSNR` against `exact.decode_frame(frame, &mut pool)` for every frame.
     - **Gate rule:** Print measured worst-case `(max_abs_diff, mean_abs_diff, min_psnr)` on GTX 1070 Ti first. Only flip `playback_c.c` to allow `AV_CODEC_ID_MPEG4 && device == HK_PLAYBACK_NVDEC` once verified visually and quantitatively (expected: `max_abs_diff <= 2` / `mean_abs_diff < 0.1` / `PSNR >= 48 dB` on SP/ASP, or `0` if IDCT matches), and lock that tight bound into the test.

---

## Workstream 3: Heavy-Script Subtitle Rendering (~8 ms of 14.5 ms on 1080p MPEG-4)

### 3.1 Why Subtitles Cost ~8 ms Processor Time in `blackbox.video.playback.1080p` vs 0.91 ms in `subtitles.heavy.video_1080p`

Reconciling the two numbers in `docs/rewrite/perf.md` exposes the exact bottlenecks:
- In `subtitles.heavy.video_1080p` (`src/libass/benches/subtitle_overlay_perf.rs:148-167`), `LibassRenderer::render_scaled` (`draw_shared`) takes **0.91 ms p95 (0.71 ms p50) wall time**. In `altqx/libass` README (`bc5e3804`), `ass_render_frame` alone on the same 48-event `heavyScript` at 1080p takes **0.83 ms p50 serial** (1.22 ms mean) vs **0.52 ms p50 wall time on 6 threads**.
- In `blackbox.video.playback.1080p` (`tools/perf/blackbox-video-playback.py:42-70,124-140`), the metric is **whole-tree CPU time (`utime + stime` summed across all threads)** divided by presented frames, AND playback goes through `SeamSubtitlePort::render_timed` -> `LibassRenderer::render_into` -> `overlay_to_gpui` -> `wgpu_renderer::upload_video_plane`—a **different, much heavier path** than `draw_shared`:

```text
subtitle-draw thread (src/video/src/draw_thread.rs)
  └─ SeamSubtitlePort::render_timed (src/app/src/video_source.rs:238-396)
       ├─ LibassRenderer::render_into (src/libass/src/renderer.rs:994-1124)
       │    ├─ ass_render_frame -> dispatch_frame (renderer.rs:48-89)
       │    │    ├─ flush_events  -> rayon 6-thread in_place_scope (ass_render.c:2992)
       │    │    └─ flush_clips   -> rayon 6-thread in_place_scope (ass_render.c:823)
       │    └─ clear_and_blend_bands (blend.rs:1244-1315)
       │         ├─ clears ONE union prev_dirty (~95% of 1920x1080 = ~7.8 MiB)  [NO DrawnBoxes, NO repaint_changes!]
       │         └─ blends ALL 48+ bitmaps (incl. 24 static drawings) via 3rd rayon 6-thread in_place_scope
       └─ returns Arc<Vec<u8>> (8.29 MiB RGBA8)
UI thread (src/app/src/video_source.rs:983-1023)
  └─ overlay_to_gpui (video_source.rs:616-645)
       ├─ pool.take_copy(overlay.pixels.as_slice())  <-- FULL 8.29 MiB memcpy #1!
       └─ dirty_rect: None                           <-- disables partial upload!
wgpu_renderer (gpui_renderer_wgpu-0.3.0/src/wgpu_renderer.rs:2426-2437,2266)
  └─ upload_video_plane -> queue.write_texture       <-- FULL 8.29 MiB staging copy #2 + PCIe upload!
```

### 3.2 Concrete Remaining Costs, Ranked by Expected Processor-Time Savings

| Rank | Bottleneck & Primary Source | Current Cost on 1080p `heavyScript` | Expected CPU-ms Saved | Complexity / Risk |
|---:|---|---|---:|---|
| **1** | **Unused GPU R8 Atlas (`ass_frame_pack_atlas`)** — `altqx/libass` (`libass/ass_atlas.c`) and `src/libass/src/renderer.rs:1128-1350` already implement shelf-packed R8 coverage atlas + 32-byte `ASS_AtlasInstance` quads + `pixels_changed` / `instances_changed` dirty flags, benchmarked in `subtitle_overlay_perf.rs:183-220`, but live playback still CPU-blends 8.29 MiB RGBA8 | Eliminates 100% of `clear_and_blend_bands` (7.8 MiB clear + 48-event AVX2 blend across 6 threads), 100% of `overlay_to_gpui` 8.29 MiB `memcpy`, and replaces 8.29 MiB RGBA8 GPU upload with ~1–2 MiB R8 upload (0 B when `pixels_changed == 0`) | **~3.5 – 5.0 ms** *(estimate)* | Medium (requires `PaintSubtitleAtlas` / R8 instanced quad pipeline in `altqx/gpui` wgpu + D3D11) |
| **2** | **Rayon 6-thread busy-spin & multi-thread CPU accounting** — `overlay_pool()` (`src/libass/src/blend.rs:1126-1143`) uses `rayon::ThreadPool` (`MAX_OVERLAY_THREADS = 6`) for `dispatch_frame` (`renderer.rs:48-89`, called twice/frame by `flush_events` & `flush_clips`) and `clear_and_blend_bands` (`blend.rs:1244-1315`). Between 24 fps frames (41.7 ms), rayon's default work-stealing `Sleep` busy-spins 5 workers before futex-parking, multiplying whole-tree `utime + stime` even though serial 1080p `ass_render_frame` is only 0.83 ms p50 (`altqx/libass` README `bc5e3804`) | Multi-core spin + futex wake/park × 3 bursts/frame × 5 workers + cache-line bouncing on `FrameBatch` | **~1.5 – 3.0 ms** *(estimate)* | **Low** (contained to `src/libass/src/blend.rs` & `renderer.rs`: replace rayon with a zero-spin futex/condvar pool or gate intra-frame fan-out on playback/resolution thresholds) |
| **3** | **Full 8.29 MiB RGBA8 double-copy + `dirty_rect: None` on the CPU overlay path** — `overlay_to_gpui` (`src/app/src/video_source.rs:635,643`) copies all 8.29 MiB via `pool.take_copy`, and `wgpu_renderer` (`wgpu_renderer.rs:2427,2266`) copies all 8.29 MiB again via `queue.write_texture`. Meanwhile `WgpuVideoUploads` (`video_upload.rs:34`) **already supports `VideoPixelFormat::Rgba8Premul`** for zero-copy Vulkan staging memory! | 16.6 MiB/frame of unnecessary CPU `memcpy` + full-frame PCIe transfer on every subtitle change (also benefits VSFilterMod & non-atlas fallback) | **~1.2 – 2.2 ms** *(estimate; subsumed for libass by #1, still wins for VSFilterMod & immediate interim)* | **Low–Medium** (zero-copy `Arc<Vec<u8>>` or `WindowMemory` lent `Rgba8Premul` + safe accumulated `dirty_rect` in `video_source.rs` + `gpui`) |
| **4** | **Missing `DrawnBoxes` + `repaint_changes` in `LibassRenderer::render_into`** — `render_into` (`renderer.rs:1067-1102`) clears a single union `prev_dirty` rect (~95% of 1080p for 24 spread-out signs) and blends all 48+ bitmaps every frame, whereas `draw_shared` (`renderer.rs:795-865,1375-1425`) uses tight per-bitmap `DrawnBoxes` and skips unchanged bitmaps (half of `heavyScript`: the 24 static `Dialogue: 1` vector drawings!). `SubtitlePoolState` (`video_source.rs:42,90-116`) also rotates across `MAX_SUBTITLE_SURFACES = 8` buffers, preventing delta reuse. | ~7.8 MiB redundant clears + 24 redundant vector-drawing blends per frame | **~0.5 – 1.0 ms** *(estimate; subsumed for libass by #1)* | **Low** (pass per-slot `DrawnBoxes` in `SeamSubtitlePort` / `LibassRenderer::render_into`) |

#### Important Interaction Between #1 (GPU R8 Atlas) and #2 (Worker Spin)

- Notice that **#1 (GPU R8 Atlas)** eliminates `clear_and_blend_bands` (the 3rd rayon burst per frame) AND both 8.29 MiB RGBA8 copies (#3) AND all CPU blending (#4) in one clean architectural step.
- **#2 (Zero-spin worker pool / playback threading policy)** is **orthogonal** to #1 because `ass_render_frame` itself still calls `dispatch_frame` (`flush_events` + `flush_clips`) to rasterize/blur bitmaps before `ass_frame_pack_atlas` packs them!
- Together, #2 (cutting rayon spin/thread overhead during 24 fps 1080p playback) + #1 (GPU R8 atlas, or #3+#4 as a fast-landing stepping stone) are projected to cut the ~8 ms subtitle processor time down to **~1.5 – 2.5 ms** *(estimate)*: ~0.9–1.2 ms for `ass_render_frame` + ~0.2–0.4 ms for `ass_frame_pack_atlas` + ~0.2–0.4 ms for R8 upload & GPU draw.

#### Exact API Seam for GPU R8 Subtitle Atlas (`altqx/gpui` + `hikari`)

1. **`altqx/gpui` (`gpui`, `gpui_renderer_wgpu`, `gpui_renderer_d3d11`):**
   - Add a `SubtitleAtlasFrame` / `PaintSubtitleAtlas` primitive to `Scene` (`scene.rs`), alongside `PaintVideoFrame`:
     - `surface_id: VideoSurfaceId` (reuses `SUBTITLE_SURFACE_ID`)
     - `bounds: Bounds<ScaledPixels>`, `content_mask: ContentMask<ScaledPixels>`
     - `frame_size: Size<u32>` (coordinate space of `ASS_AtlasInstance` `dst_x/dst_y`)
     - `atlas_generation: u64` (only re-upload R8 texture pages when `pixels_changed != 0`)
     - `atlas_width: u32`, `atlas_height: u32`, `atlas_pages: u32`, `r8_pixels: Option<Arc<[u8]>>` (or lent staging buffer)
     - `instances: Arc<[SubtitleAtlasQuad]>` (matches `ASS_AtlasInstance`: `dst_x/y`, `src_x/y`, `w/h`, `page`, `rgba` straight color; premultiplied in fragment shader using `R8Unorm` coverage × `color.a` with `PremultipliedAlpha` blend state).
   - Add a single instanced pipeline (`subtitle_atlas`) in `wgpu_renderer.rs` and `directx_renderer.rs` using `TextureFormat::R8Unorm` / `DXGI_FORMAT_R8_UNORM` (single 2D texture or 2D array for `n_pages`), uploading only when `atlas_generation` advances.
2. **`hikari` (`src/seams`, `src/libass`, `src/video`, `src/app`, `src/panel-video`):**
   - `SubtitleRenderer::render_atlas_into` (`src/seams/src/services.rs:346`) and `LibassRenderer::render_atlas_into` / `with_packed_atlas` (`src/libass/src/renderer.rs:1128-1350`) **already exist**.
   - Extend `OverlayFrame` (`src/video/src/overlay.rs`) with an `OverlayContent::Atlas(Arc<PackedSubtitleAtlas>)` variant alongside `Pixels(OverlayPixels)` (kept for VSFilterMod and PNG snapshots via `subtitles_image`).
   - In `VideoStageElement::paint` (`src/panel-video/src/stage.rs:471-482`), call `window.paint_subtitle_atlas(...)` when the overlay is an atlas, falling back to `window.paint_video_frame(...)` for RGBA8 overlays (VSFilterMod).

---

## Wave 2 Implementation Plan (Disjoint PRs)

Each PR below has non-overlapping file ownership (except the single `Cargo.toml`/`Cargo.lock` pin bump when an `altqx/gpui` tag lands) and can be verified independently before moving to the next:

### PR 1 — `altqx/gpui`: Sound `AnyView::cached` for Non-View Entities (`gpui` PR + `hikari` pin)
- **Scope (`altqx/gpui`):**
  - `gpui-0.3.0/src/window.rs`: track `dirty_entities: FxHashSet<EntityId>` populated in `invalidate_entities` and cleared in `draw`.
  - `gpui-0.3.0/src/view.rs`: check `!element_state.accessed_entities.iter().any(|id| window.dirty_entities.contains(id))` in `prepaint_view`.
  - Add unit test in `gpui` verifying a cached view invalidates when a read non-view entity notifies, while an unrelated sibling cached view stays cached.
- **Dependency:** None (first PR to land so PR 2 is sound by construction).

### PR 2 — `hikari`: Enable Retained Panel & Chrome Caching (`hikari-dock`, `hikari-app`, `hikari-panel-video`)
- **Scope (`hikari`):**
  - `src/dock/src/chrome.rs`: wrap `panel.cached(full_panel_style)` in `AccessibleTabGroupRenderer::render_active_panel` (plus sidebar & floating panel hosts in `src/dock/src/sidebars.rs`, `src/dock/src/floating.rs`).
  - `src/app/src/main.rs`: wrap `self.chrome` and `self.status_bar` in `.cached(...)` with explicit heights.
  - `src/panel-video/src/stage.rs:495`: replace `window.on_next_frame(|window, _| window.refresh())` with `view.update(cx, |_, cx| cx.notify())`.
  - Audit global reads in cached views (`GridPanelView`, `AudioPanelView`, `VideoPanelView`, `WindowChrome`, `StatusBarHost`) and add integration tests verifying that scrolling Grid, scrubbing Audio, or presenting a Video frame does **not** re-render sibling cached panels, while focus/theme/resize/selection changes **do** invalidate them.
- **Expected impact:** Directly drops `blackbox.grid.scroll.50k`, `blackbox.audio.waveform_scroll_zoom`, `blackbox.audio.spectrum_render`, `blackbox.audio.scrub`, and `blackbox.video.playback.1080p` (plain H.264 + heavy MPEG-4) by ~1.0–3.5 ms/frame.

### PR 3 — `hikari`: Audio Panel Internal Caching (`hikari-audio-panel`)
- **Scope (`hikari`):**
  - `src/audio-panel/src/view.rs`: cache `WaveformColumns` keyed by `(audio_generation, position_sample, width, height, samples, scale)` so drag-scrub skips `legacy_waveform`; split static audio chrome (button row, slider column, scroll track) into a cached child view.
  - `src/audio-panel/src/paint.rs`: cache shaped timescale/cursor `ShapedLine`s instead of shaping 2–3× per label per frame.
- **Expected impact:** Cuts `blackbox.audio.scrub` (1.92 ms -> < 0.7 ms), `waveform_scroll_zoom`, and `spectrum_render` below `qt-final` and toward the 2× floor.

### PR 4 — `hikari`: NVDEC MPEG-4 Frame-by-Frame Verification & Enablement (`hikari-ffms2`)
- **Scope (`hikari`):**
  - `tests/fixtures/playback/make-fixtures.sh` & `src/ffms2/tests/video_decode.rs`: add `mpeg4-simple.mkv`, `mpeg4-bframes.mkv`, `mpeg4-qpel.mkv`, and 1080p MPEG-4 comparison test against FFMS2 on `HIKARI_TEST_PLAYBACK=hardware` (GTX 1070 Ti), measuring exact per-plane max/mean diff and PSNR.
  - `src/ffms2/playback_c.c`: allow `AV_CODEC_ID_MPEG4` on `HK_PLAYBACK_NVDEC` (playback only), guarding against unsupported GMC/sprite/data-partitioning streams so they fall back cleanly to FFMS2.
- **Expected impact:** Saves ~1.5–2.0 ms/frame CPU time on `blackbox.video.playback.1080p` (heavy MPEG-4).

### PR 5 — `hikari`: Eliminate Libass Rayon Busy-Spin & Redundant RGBA8 Copies (`hikari-libass`, `hikari-app`)
- **Scope (`hikari`):**
  - `src/libass/src/blend.rs` & `src/libass/src/renderer.rs`: replace rayon's spinning `ThreadPool` with a park-immediately worker pool (zero spin-wait CPU burn) and tune playback fan-out threshold so 1080p 24 fps playback doesn't burn multi-core wake/spin overhead while 4K / interactive scrub retains full parallel wall-time speedup.
  - `src/app/src/video_source.rs` & `src/app/src/picture_memory.rs`: eliminate `pool.take_copy` (8.29 MiB `memcpy`) on the RGBA8 overlay path by lending `Rgba8Premul` staging memory (`WindowMemory`) or zero-copy `Arc<Vec<u8>>`, and fix dropped-frame `dirty_rect` tracking (`video_source.rs:643`).
  - `src/libass/src/renderer.rs`: add per-slot `DrawnBoxes` clearing to `render_into` (avoiding full-union 7.8 MiB clears).
- **Expected impact:** Saves ~2.5–4.5 ms/frame processor time on `blackbox.video.playback.1080p` (heavy subtitles) with zero GPU shader changes, while also accelerating VSFilterMod and paused seeks.

### PR 6 — `altqx/gpui` + `hikari`: GPU R8 Subtitle Atlas Pipeline (`ass_frame_pack_atlas`) & Optional `Scene::replay` Fast Path
- **Scope:**
  - `altqx/gpui` (`scene.rs`, `gpui_renderer_wgpu`, `gpui_renderer_d3d11`): add `PaintSubtitleAtlas` R8 instanced quad pipeline so `ass_frame_pack_atlas` renders directly on the GPU without CPU RGBA8 blending.
  - `hikari` (`src/video/src/overlay.rs`, `src/app/src/video_source.rs`, `src/panel-video/src/stage.rs`): wire `LibassRenderer::render_atlas_into` / `with_packed_atlas` for live video playback (retaining RGBA8 fallback for VSFilterMod and PNG snapshots).
  - *(Conditional on Quiet Window profiling after PR 2–5)*: add `Scene::replay_region` order-offset fast path in `altqx/gpui` if `BoundsTree::insert` during cached-panel replay exceeds ~0.2 ms/frame.
- **Expected impact:** Eliminates remaining CPU subtitle blending & RGBA8 bandwidth (~1.5–2.5 ms additional savings on top of PR 5), bringing `blackbox.video.playback.1080p` (heavy subtitles) well under `qt-final` (8.81 ms) and toward the 2× floor (4.41 ms).

### PR 7 — Quiet-Window Measurement & `perf-exceptions.toml` Cleanup
- Run the beta.9 quiet measurement session on `sapphire` (GTX 1070 Ti) comparing `beta.9` and `qt-final` in the same session for all 6 rows of #2690, update `docs/rewrite/perf.md`, and remove every row that clears the 2× floor from `docs/rewrite/perf-exceptions.toml`.
