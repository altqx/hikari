# Rewriting the UI in GPUI: research

The owner plans to rewrite HikariSub's UI in GPUI, remove our C++, our C++ tests and Qt, and end with a Rust app whose crates live under `src/`. This note checks GPUI and gpui-component against what HikariSub does today.

Researched 2026-12-10. Sections 1 to 9 are facts from primary sources, each with a verdict. Section 10 holds the only recommendations.

## Sources and pins

- **GPUI.** The standalone repo `github.com/zed-industries/gpui`. Release tag `v0.3.0` is commit `531fd5df2f7fb9c6f8406f885c5254dfa5755ba9` (2026-12-09). `main` was `e07b87418a79942b9d802b5b262d80c1677a07f6` (2026-12-10), 31 commits later. `G/` below means `https://github.com/zed-industries/gpui/blob/e07b87418a79942b9d802b5b262d80c1677a07f6/`. Every code fact marked **(v0.3.0 too)** was also found at the tag with `git grep`.
- **gpui-component.** `github.com/longbridge/gpui-component`, whose README and crates now call it "GPUI Kit" and point at `longbridge/gpui-kit`. Release tag `v0.13.0` is `24bbe05a8345e463355792e6d070f2269aec2e7a` (2026-12-07). `main` was `38686fcff7d9c1224bfe327c2cf4c4c9d9bd337f` (2026-12-10). `GC/` below means `https://github.com/longbridge/gpui-component/blob/38686fcff7d9c1224bfe327c2cf4c4c9d9bd337f/`.
- **crates.io.** The API at `https://crates.io/api/v1/crates/<name>`, read on 2026-12-10.
- **Dependency checks.** Two throwaway `cargo generate-lockfile` + `cargo metadata` + `cargo tree` runs in `/tmp`, with nothing built:
  - `gpui = "=0.3.0"` and `gpui_platform = "=0.3.0"` with `wayland` and `x11`;
  - the same two pinned by git tag `v0.3.0`.
- **HikariSub.** `origin/main` at `667726f9a`.
- **Owner decisions.** The answers given earlier today (Q1108–Q1129) are taken as given: pin GPUI to a release tag from `github.com/zed-industries`, Fluent for translations, keep libass, FFmpeg + FFMS2, LuaJIT, Hunspell, MeCab + UniDic, fontconfig and PCRE2, and CI on Linux and Windows only.

## Summary

| # | Question | Verdict | In one line |
|---|---|---|---|
| 1 | Version, stability, MSRV, licence, patches, pinning | fits with work | 0.3.0 is the first release from the new standalone repo. It is pre-1.0, has no MSRV, and is Apache-2.0. Its patches are optional. A tag pin resolves to one git source. |
| 2 | Renderers and platforms | fits | Metal, D3D11, and wgpu on Vulkan or GL. AlmaLinux 9 ships Mesa 26.1.1. A software adapter is used only when no GPU works. |
| 3 | Custom drawing and video | **blocker** | No custom shaders and no custom render pass. Off macOS, video can only go through the BGRA image atlas, so we need a fork or an upstream primitive. |
| 4 | Text and IME | fits with work | Shaping, bidi, OpenType features, fallback and per-run fonts and colours are all there. IME is text-input-v3, XIM, IMM32 and NSTextInputClient, with no TSF and no direct IBus or Fcitx. |
| 5 | Accessibility | fits with work | AccessKit on macOS, UIA and AT-SPI, with roles, names, states and actions. Live regions need gpui-component's element or our own. |
| 6 | gpui-component widgets | fits with work | Dock, virtual table and list, code editor, tree, menus, dialogs, settings and themes are all there. No floating panels. The released 0.13 builds on a different GPUI (`gpui-pre`). |
| 7 | Windows, menus, OS integration | fits with work | Native menu bar only on macOS. No tray and no single-instance support. URL-scheme registration only on macOS. The rest fits. |
| 8 | Testing | fits | Deterministic test platform and clock, simulated input, seeds, and headless renderers. No IME composition helper. |
| 9 | Qt → Rust replacements | fits with work | Every row has a GPL-3-compatible crate, or our own bridge for the C libraries we keep. |
| 10 | Risks and spike | — | Video, docking parity and churn come first. |

## 1. Version, cadence, stability, MSRV, licence, patches

**Verdict: fits with work.**

### Facts

- **Version.**
  - crates.io lists `gpui` 0.3.0 (2026-12-09), then 0.2.2 (2025-10-22), 0.2.1 and 0.2.0 (2025-10). Pre-release tests and a 2022 `0.1.0` are yanked.
  - `gpui_platform` has only 0.3.0.
  - The repo's only tag is `v0.3.0`.
- **The standalone repo is new.**
  - Its history is Zed's filtered history. The last Zed-numbered PR in it is zed#68029, on 2026-12-09.
  - Its own PR numbers start then. For example, "Add the GPUI documentation book (#16)" is dated 2026-12-09.
  - So the cadence has no track record yet. `RELEASE_NOTES.md` defines the process: changes go under **Unreleased**, which becomes the version when a release is cut. (`G/RELEASE_NOTES.md`)
- **Stability.**
  - "GPUI is pre-1.0 and evolves actively alongside Zed and Delta, so releases can include breaking API changes." (`G/README.md` "Pre-1.0 Status")
  - The versioning page says to upgrade `gpui` and `gpui_platform` together, and that mixing copies gives "two distinct Rust types named `App`". (`G/docs/src/reference/versioning.md`)
  - The Unreleased notes already list three breaking changes, among them the accesskit 0.24 → 0.25 bump. (`G/RELEASE_NOTES.md`)
- **MSRV.**
  - "GPUI makes no guarantees about a minimum supported Rust version (MSRV) and tracks the latest stable release." (`G/README.md#L17`)
  - Its own `rust-toolchain.toml` pins `1.100.0`. Ours pins `1.100.1` (`rust-toolchain.toml`).
- **Licence.**
  - Apache-2.0. (`G/README.md`, `G/crates/gpui/Cargo.toml#L8`)
  - Apache-2.0 is compatible with GPL-3.0, not with GPL-2.0-only. We are GPL-3.0-or-later (`rust/Cargo.toml`).
  - Bundled fonts carry their own licences. (`G/README.md` "License")
- **Licences of the resolved graph (GPUI 0.3.0 + gpui-component 0.13.0, 791 packages).**
  - Every licence is permissive, or offers a permissive choice: MIT, Apache, BSD, ISC, Zlib, Unicode-3.0, CC0, 0BSD, BSL-1.0, MPL-2.0 (3 crates).
  - One crate is `Apache-2.0 OR GPL-2.0-only`, where we take Apache.
  - The only package without a licence was the throwaway probe crate itself.
- **Patches the README asks apps to add.** All four are optional, under "Optional Dependency Patches": "If you need a fix, add the matching entry to your application's root `Cargo.toml`". (`G/README.md#L33-L56`)

  | Patch | Why (README) | Linux | Windows | macOS |
  |---|---|---|---|---|
  | `calloop` → `zed-industries/calloop` `3759371f…` | Limits idle callbacks to about 10 ms per dispatch, so a flood can't starve input and display events. "Not in any calloop release." | yes, if we hit it | no | no |
  | `khronos-egl` → `zed-industries/khronos-egl` `42214b36…` | Returns an error instead of panicking when an EGL call fails but `eglGetError` says success, which "some drivers do". "Not upstream." | yes, for the GL backend | no | no |
  | `windows-capture` → `zed-industries/windows-capture` `f0d6c1b6…` | Monitor names in the screen-capture list. Only with the `screen-capture` feature. | no | only with `screen-capture` | no |
  | `wasm_thread` → `zed-industries/wasm_thread` `0cf96c77…` | Silences a wasm-bindgen warning. Web only. | no | no | no |

- **Pinning a git tag.**
  - The tag-pin probe resolved 637 packages. The only git source was `git+https://github.com/zed-industries/gpui?tag=v0.3.0#531fd5df…`. The forks `zed-font-kit` and `zed-xim` came from crates.io, because at `v0.3.0` the workspace names them by crates.io version. (`v0.3.0:Cargo.toml` line 51, `v0.3.0:crates/gpui_platform_linux/Cargo.toml` line 127)
  - On `main`, the same forks are git dependencies again. (`G/Cargo.toml#L52-L53`, `G/crates/gpui_platform_linux/Cargo.toml#L128`) A later tag may therefore bring more git sources.
  - Cargo records a git dependency's commit in `Cargo.lock`. `cargo fetch --locked` stores it in `~/.cargo/git`, and `--frozen` builds offline after that. Our "fetch with `--locked`, build `--frozen`" rule ([ADR 0038](../adr/0038-new-and-reworked-code-is-rust.md)) therefore still works. Taking any of the optional patches adds one more git source each.
  - Since the crates.io 0.3.0 release and the tag are the same version, a crates.io pin would also satisfy ADR 0038's "crates.io only" without the Q1116 exception.
- **Duplicate versions.**
  - GPUI 0.3.0 alone, resolved for Linux, has 39 duplicated crate versions (`cargo tree -d`). Among them: `ashpd` 0.13/0.14, `zbus` 5/6, `fontdb` 0.23/0.24, `harfrust` 0.5/0.12, `read-fonts`, `skrifa`, `hashbrown` ×3, `thiserror` 1/2, `syn` 2/3.
  - ADR 0038 requires "no duplicate versions" in `cargo-deny`.

### What it means

The tag pin is clean today. The cost is the no-duplicates rule, which needs a list of exceptions, and a framework with one release and no MSRV promise.

## 2. Renderers, platforms and minimum needs

**Verdict: fits.**

### Renderers per platform

- **The README.** "Draws directly on each platform's graphics API (`Metal`, `DirectX 11`, `wgpu`, WebAssembly)". (`G/README.md#L21`)
- **macOS: Metal.**
  - The renderer is `G/crates/gpui_platform_apple/src/metal_renderer.rs`.
  - The docs: "Its shader build targets macOS 12.0 (Monterey), but that setting doesn't establish the minimum macOS version for a standalone GPUI release." (`G/docs/src/platforms/macos.md#L14`)
  - Text needs the `font-kit` feature.
- **Windows: Direct3D 11 and DirectWrite.**
  - From the docs: "Use a GPU and driver that support Direct3D 11." (`G/docs/src/platforms/windows.md#L52`)
  - The device asks for feature levels 11_1, 11_0 or 10_1. (`G/crates/gpui_renderer_d3d11/src/directx_devices.rs#L160-L166`)
  - A release build compiles shaders with the Windows SDK's `fxc.exe`. (`G/docs/src/platforms/windows.md`)
- **Linux: wgpu 31.0.1.**
  - The crate enables the `vulkan` and `gles` features (`G/crates/gpui_renderer_wgpu/Cargo.toml`), and the instance asks for `Backends::VULKAN | Backends::GL`. (`G/crates/gpui_renderer_wgpu/src/wgpu_context.rs#L492-L500`, **v0.3.0 too**)
  - Adapters sort by discrete before integrated before others, then Vulkan before GL. Each one is tested by configuring the real surface, and the first that works is used. (`wgpu_context.rs#L522-L600`, `#L615-L660`)
  - The device needs only wgpu's `downlevel_defaults`, or `downlevel_webgl2_defaults` on GL without storage buffers. (`wgpu_context.rs#L460-L468`)
  - Without `DUAL_SOURCE_BLENDING`, subpixel text is turned off with a warning. (`wgpu_context.rs#L440-L458`)
- **Linux needs.** "a graphics driver that provides a compatible Vulkan or OpenGL adapter … GPUI doesn't document a minimum distribution, kernel, or glibc version." (`G/docs/src/platforms/linux.md#L15-L18`)

### Software fallback

- **Linux.**
  - A CPU adapter (llvmpipe, lavapipe) is in the sort, last. It is picked only if no other adapter configures the surface.
  - After a device loss, the context is rebuilt with `new_rejecting_software`, so it doesn't fall back to the CPU then. (`wgpu_renderer.rs#L2232`)
  - `GpuSpecs.is_software_emulated` reports the case. (`G/crates/gpui/src/gpui.rs#L346`)
- **Windows.** Headless rendering on machines without a GPU gets the WARP adapter. (`G/crates/gpui_renderer_d3d11/src/headless.rs#L24`)

### Our platform floors

- **AlmaLinux 9.**
  - The 9 repos ship `mesa-vulkan-drivers-26.1.1-1.el9.alma.1`, `mesa-libEGL-26.1.1`, `vulkan-loader-1.4.341.0` and `glibc-2.34-290.el9_9`. (`https://repo.almalinux.org/almalinux/9/AppStream/x86_64/os/Packages/` and `…/BaseOS/…`)
  - Mesa 26 is newer than anything wgpu's downlevel limits need. GPUI documents no glibc floor, so the binary's glibc floor is whatever we build on. The floor build must happen on AlmaLinux 9, as it does today.
- **X11 and Wayland.**
  - Both are features of `gpui_platform`. With both enabled, Wayland wins when `WAYLAND_DISPLAY` is set, and there's no retry on X11 if it fails. (`G/docs/src/platforms/linux.md#L62-L66`)
  - Wayland needs `xdg-shell`.
  - Every other protocol is bound with `.ok()`, so it is optional: fractional scale, viewporter, decorations, cursor shape, text-input, layer shell, activation. (`G/crates/gpui_platform_linux/src/linux/wayland/client.rs#L280-L316`)
  - Hyprland isn't named in GPUI's docs. Since nothing beyond `xdg-shell` is required, it should run. Not run here.
- **Windows 10/11.** D3D11 at feature level 10_1 or above runs on both. GPUI states no Windows minimum: "Test your app on the oldest Windows version you plan to support." (`G/docs/src/platforms/windows.md`)
- **macOS 13+.** It fits Metal and the macOS 12 shader target. Out of CI scope by Q1129.

## 3. Custom drawing and video

**Verdict: blocker until we fork or upstream a primitive.**

### What an app can draw

- **The scene's primitives** are fixed. (`G/crates/gpui/src/scene.rs#L493-L503`)

  ```rust
  pub enum Primitive {
      Shadow, Quad, Path, Underline,
      MonochromeSprite, SubpixelSprite, PolychromeSprite,
      Surface, NativeView,
  }
  ```

- **The public `Window` paint calls** (`G/crates/gpui/src/window.rs`):
  - `paint_quad` (`#L5517`);
  - `paint_path`, with `PathBuilder` fill and stroke (`#L5629`; `G/crates/gpui/src/path_builder.rs#L63`);
  - `paint_underline` and `paint_strikethrough`;
  - `paint_glyph` and `paint_emoji`;
  - `paint_svg` (`#L5849`);
  - `paint_image` (`#L5941`);
  - `paint_surface`, macOS and iOS only (`#L6059`);
  - `paint_layer`;
  - the shadow calls.
- **The `canvas()` element** gives a closure for prepaint and paint. (`G/crates/gpui/src/elements/canvas.rs#L10`)
- **Custom shaders.**
  - There is no API for an app's own shader, pipeline or render pass. No `Primitive` variant takes user code, and `Window` exposes no GPU device. The only GPU call is `gpu_specs()`, which reports. (`window.rs#L7993`)
  - The README says the examples cover "custom shaders" (`G/README.md#L31`). No such example exists in `crates/gpui/examples/`, and `git log` shows none was ever added or removed there.
- **Native views.**
  - `PaintNativeView` shows a platform view beneath the window's content. (`scene.rs#L1189`)
  - Only macOS implements `attach_native_view`. Its default returns `None`, "when the platform cannot composite native views". (`G/crates/gpui/src/platform.rs#L1376-L1392`; `G/crates/gpui_platform_macos/src/window.rs#L2265`)

### How an image reaches the screen

1. `RenderImage` is "A cached and processed image, in BGRA format". Each `RenderImage::new` takes a new `ImageId`. (`G/crates/gpui/src/assets.rs#L42-L69`)
2. `paint_image` looks the image up in the sprite atlas by `(image_id, frame_index)`. On a miss it uploads the bytes. (`window.rs#L5941-L6050`)
3. In the wgpu atlas, a tile over 512 px on either side gets its own texture of exactly that size, created with `create_texture`. (`G/crates/gpui_renderer_wgpu/src/wgpu_atlas.rs#L22-L27`, `#L421-L465`, **v0.3.0 too**)
4. Each upload is copied into a pending buffer with `into_owned()`. When the atlas format is `Rgba8Unorm`, every pixel is also byte-swapped on the CPU. The copies go to the GPU with `queue.write_texture` at the next flush. (`wgpu_atlas.rs#L507-L556`, `#L657-L668`, **v0.3.0 too**)
5. Old images leave through `Window::drop_image` (`window.rs#L6079`), or are evicted once inactive images pass 64 MiB. (`window.rs#L1237`)

### Cost for video

- **CPU conversion.** Every decoded frame must be converted to BGRA on the CPU first.
- **One new texture per frame.** Each frame becomes a new `RenderImage`, so a new dedicated texture.
- **One extra CPU copy per frame.** It comes from the upload path above.
- **Bandwidth.** 1080p BGRA is 8,294,400 bytes per frame, about 498 MB/s at 60 fps. 4K at 120 fps is about 4 GB/s.
- **What we lose.** HikariSub today uploads Y, Cb and Cr planes and converts them on the GPU in its own scene-graph node (`src/ui/ycbcr_node.h`, `src/ui/shaders/ycbcr.frag`). That has no equivalent in GPUI off macOS.

### The macOS surface path

- **The pipeline.**
  - `PaintSurface` carries a `CVPixelBuffer`, and only on macOS and iOS. (`scene.rs#L1169-L1175`)
  - Metal accepts only `kCVPixelFormatType_420YpCbCr8BiPlanarFullRange`, which is 8-bit NV12 at full range. (`G/crates/gpui_platform_apple/src/metal_renderer.rs#L1184-L1275`)
  - It converts with one fixed full-range BT.601 matrix. (`G/crates/gpui_platform_apple/src/shaders.metal#L959-L968`)
- **The other renderers skip it.** wgpu ignores the batch: "Surfaces are macOS-only for video playback and are not implemented by the WGPU renderer." (`G/crates/gpui_renderer_wgpu/src/wgpu_renderer.rs#L1560-L1562`) D3D11's `draw_surfaces` returns `Ok(())` and draws nothing. (`G/crates/gpui_renderer_d3d11/src/directx_renderer.rs#L966-L971`)
- **It isn't general.** It is macOS-only, 8-bit only, and fixed to one matrix. It doesn't cover limited range, BT.709 or BT.2020, or 10-bit, all of which our YCbCr node handles.

### What a video-frame primitive would need

This is an estimate from the size of today's code, not a design.

- **`gpui`.** `scene.rs`, `window.rs` and `platform.rs`:
  - a new primitive and batch, modelled on `PaintSurface` (about 30 lines today);
  - a `paint_video_frame` call;
  - a platform-neutral handle for persistent plane textures that the app updates in place, so there's no new texture per frame.
- **wgpu.** `wgpu_renderer.rs` (3,258 lines), `shaders.wgsl` (1,507 lines), and the WebGL and storage variants beside it:
  - a pipeline with two or three plane bindings;
  - a uniform for matrix, range and bit depth;
  - a GL path for adapters without storage buffers.
- **D3D11.** `directx_renderer.rs` (1,971 lines) and `shaders.hlsl` (1,420 lines). The shaders are built with `fxc`.
- **Metal.** `metal_renderer.rs` and `shaders.metal`: widen the existing NV12 path. Its `draw_surfaces` is 91 lines.
- **The test platform.** A no-op.
- **Size.** Roughly 1,000–1,500 lines over about 10 files, plus tests per renderer.
- **Upstream route.** GPUI's feature process wants a Discussion first for a new public API. (`G/docs/feature-process.md`)

## 4. Text and IME

**Verdict: fits with work.**

### Shaping

- **Linux** uses cosmic-text 0.19.0 with `Shaping::Advanced`. (`G/crates/gpui_renderer_wgpu/Cargo.toml#L28`; `G/crates/gpui_renderer_wgpu/src/cosmic_text_system.rs#L854-L862`, **v0.3.0 too**)
  - cosmic-text shapes with harfrust. Its `ShapeLine` runs `unicode_bidi::BidiInfo` and reorders runs visually. (cosmic-text 0.19.0 `src/shape.rs` lines 1348 and 1514, read from the crates.io source)
- **Windows** uses DirectWrite.
  - Bidi levels come from DirectWrite (`glyphrun.bidiLevel`), and RTL runs are laid out in visual order.
  - There are tests for both. (`G/crates/gpui_platform_windows/src/direct_write.rs#L1544`, `#L2492`, `#L2566`)
- **macOS** uses CoreText, in `G/crates/gpui_platform_apple/src/text_system.rs`.

### Fonts and runs

- **Per run.**
  - `TextRun` holds `len`, `font`, `color`, `background_color`, `underline` and `strikethrough`. (`G/crates/gpui/src/text_system.rs#L1186-L1199`)
  - So font, size per line, and colour per run are all available.
- **OpenType features.** `FontFeatures(Arc<Vec<(String, u32)>>)` is passed to cosmic-text. (`G/crates/gpui/src/text_system/font_features.rs#L8`; `cosmic_text_system.rs#L436`)
- **Fallback.**
  - `FontFallbacks` gives a per-font chain, with the system fallback after it. (`G/crates/gpui/src/text_system/font_fallbacks.rs#L9`; `cosmic_text_system.rs#L371-L414`)
  - The Windows fallback now searches fonts added with `add_fonts` too. (`G/RELEASE_NOTES.md` Unreleased, #312)
- **Scripts.**
  - Japanese, Arabic, Thai, Tamil and Korean need HarfBuzz-class shaping, bidi and fallback, and all three are present.
  - None of these scripts was rendered in this research.
- **What it is for.** This text system draws our UI. Subtitle rendering stays with libass (Q1126), so these are needs of the UI and the editors, not of subtitle output.

### IME

- **Wayland.** `zwp_text_input_v3` is bound if present. (`G/crates/gpui_platform_linux/src/linux/wayland/client.rs#L313`)
- **X11.**
  - XIM, through Zed's `xim` fork. (`G/crates/gpui_platform_linux/Cargo.toml#L128`; `G/crates/gpui_platform_linux/src/linux/x11/xim_handler.rs`)
  - There's no direct IBus or Fcitx D-Bus module, so those work only through their XIM servers.
- **Windows.**
  - IMM32: `WM_IME_COMPOSITION`, `ImmGetContext` and `ImmSetCompositionWindow`. (`G/crates/gpui_platform_windows/src/events.rs#L155`, `#L674`, `#L1559`, **v0.3.0 too**)
  - No TSF interface (`ITfThreadMgr`) appears in the source.
- **macOS.** The view adopts `NSTextInputClient`, with `insertText:replacementRange:` and `setMarkedText:selectedRange:replacementRange:`. (`G/crates/gpui_platform_macos/src/window.rs#L214-L241`)
- **The app side.** An editable element implements `EntityInputHandler`, which includes `replace_and_mark_text_in_range` and `marked_text_range`. (`G/crates/gpui/src/input.rs`)

## 5. Accessibility

**Verdict: fits with work.**

- **Adapters.** "GPUI provides AccessKit adapters for macOS native accessibility, Windows UI Automation, and Linux AT-SPI. The Linux adapter is wired into both the Wayland and X11 backends." (`G/docs/src/app/accessibility.md#L111`)
  - The crates are `accesskit` 0.25.2, `accesskit_windows`, `accesskit_macos` and `accesskit_unix`. (`G/Cargo.toml#L55`; the platform `Cargo.toml` files)
- **The element API.**
  - `.role()`.
  - `aria_label`, `aria_description`, `aria_disabled`, `aria_expanded`, `aria_selected` and `aria_toggled`.
  - `aria_value` and the numeric values with min, max and step.
  - `aria_level` and `aria_orientation`.
  - `aria_position_in_set` and `aria_size_of_set`.
  - `aria_row_count`, `aria_row_index`, `aria_column_count` and `aria_column_index`.
  - `aria_active_descendant`, `aria_keyshortcuts` and `aria_placeholder`.
  - `on_a11y_action` for assistive actions such as Increment and Decrement.
  - Read from `G/crates/gpui/src/elements/div.rs` and the doc.
- **Custom elements.**
  - They add synthetic children with `A11ySubtreeBuilder`.
  - `parent_node()` returns `&mut accesskit::Node`, so any AccessKit property can be set. (`G/crates/gpui/src/window/a11y.rs#L337-L366`)
- **Live regions.**
  - GPUI has no `aria_live`.
  - gpui-component's `LiveRegion` writes AccessKit's `live` property itself: "GPUI elements cannot mark themselves live, so this element writes AccessKit's `live` property on its own node." (`GC/crates/component/src/live_region.rs#L7-L18`, `#L128`)
- **Keyboard and focus are the app's job.** "A role doesn't add keyboard behavior or manage focus for you." (`G/docs/src/app/accessibility.md`)
- **Completeness per platform** depends on AccessKit's adapters. It wasn't measured here.

## 6. gpui-component (GPUI Kit)

**Verdict: fits with work.**

### Release status and the GPUI it uses

- **Licence.** Apache-2.0. (`GC/crates/component/Cargo.toml#L4`, `GC/crates/base/Cargo.toml#L4`) Docs prose is also CC BY 4.0. (`GC/LICENSE-DOCS.md`)
- **Releases.** Weekly minor versions on crates.io: 0.7.0 on 2026-09-28 through 0.13.0 on 2026-12-07. A minor bump every week means a possible break every week.
- **Layers.**
  - `gpui-kit` is the one crate apps depend on.
  - It is made of `gpui-base` (unstyled behaviour) and `gpui-component` (styled). (`GC/README.md`)
- **Production use.** Longbridge Pro. (`GC/README.md#L37`)
- **Which GPUI it builds on.**
  - **Released 0.13.0** builds on `gpui = { package = "gpui-pre", version = "=0.3.16" }`. `gpui-pre` is "Zed's GPU-accelerated UI framework (gpui-pre snapshot of zed@344bcda)", published weekly. (`v0.13.0:Cargo.toml` lines 62–69; crates.io `gpui-pre`)
  - **`main`** moved to official `gpui = "=0.3.0"` and `gpui_platform = "=0.3.0"` on 2026-12-10, in "build: migrate the default runtime to official standalone GPUI (#4576)" (`8ee238fc`). No release has it yet. (`GC/Cargo.toml#L62-L63`)
  - Depending on official `gpui` 0.3.0 together with `gpui-component` 0.13.0 resolved both `gpui` 0.3.0 and `gpui-pre` 0.3.16 in one graph: two GPUI runtimes. (Probe; `cargo tree -i gpui-pre`)
  - There is also an optional `gpui-fast` backend, a Longbridge fork with "rendering and layout optimizations". (`GC/crates/kit/Cargo.toml`; crates.io `gpui-fast`)

### Widgets

| Need | What exists | Gap for HikariSub |
|---|---|---|
| Docking | `gpui-base::dock`: a centre plus left, right and bottom docks. Each is a split and tab tree with stable ids, drag between groups and regions, and `DockArea::dump` / `load` through `DockAreaState` and a `PanelRegistry`. (`GC/crates/base/src/dock/mod.rs#L1-L80`; `GC/crates/base/src/dock/state.rs#L161-L169`) | No floating panels and no tearing a panel out into its own window. `DockPlacement` is only Center, Left, Bottom or Right. We use KDDockWidgets floating windows today ([ADR 0017](../adr/0017-owned-native-docking.md)), along with per-tab layouts ([ADR 0020](../adr/0020-per-document-tab-layouts.md)) and side bars ([ADR 0032](../adr/0032-side-bars.md)). |
| Big table or list | `DataTable` on GPUI's `uniform_list`, with fixed and resizable columns, sorting and cell selection "across hundreds of thousands of rows". `virtual_list` covers items of different heights. (`GC/README.md#L43`; `GC/crates/component/src/table/state.rs#L21`) | Uniform row height in the table. Our Grid is a painted view ([ADR 0003](../adr/0003-painted-subtitle-grid.md)) and may be better drawn directly on GPUI. |
| Text input and editor | `input/`: single-line, number, OTP, textarea, and `editor.rs`, a code editor ("200K lines with Tree-sitter highlighting and LSP"). (`GC/README.md#L45`; `GC/crates/component/src/input/`) | Inline ASS tag highlighting needs our own highlighter. Not checked. |
| Tree | `tree.rs`. | — |
| Menus | `menu/`: `app_menu_bar.rs`, `context_menu.rs`, `popup_menu.rs`, `dropdown_menu.rs`. `native_menu/` holds an OS-drawn popup menu on macOS and Windows, with a GPUI-drawn fallback elsewhere. (`GC/crates/component/src/native_menu/mod.rs#L1-L35`) | — |
| Dialogs | `dialog/`, including an alert dialog. | Only in-window overlays were seen. Separate dialog windows would be our own GPUI windows. |
| Settings forms | `setting/`: pages, groups and items, with bool, dropdown, number and string fields. | Our unified Settings needs more field kinds. Not checked. |
| Theming | `theme/`, from JSON (`default-theme.json`, `schema.rs`). 21 bundled themes in `themes/`. | Our Quiet tokens ([ADR 0033](../adr/0033-quiet-visual-language.md)) map to our own theme layer over it (Q1114). |

## 7. Windows, menus and OS integration

**Verdict: fits with work.**

The `Platform` trait is the list of what GPUI offers. (`G/crates/gpui/src/platform.rs#L394`)

| Need | Status | Evidence |
|---|---|---|
| Several windows | Yes. `open_window`, a window stack, and an example that moves an entity between windows. | `platform.rs`; `G/crates/gpui/examples/move_entity_between_windows.rs` |
| Native menu bar | macOS only. On Linux and Windows `set_menus` only stores the menus, and the app draws its own bar (gpui-component `app_menu_bar.rs`). | `G/crates/gpui_platform_linux/src/linux/platform.rs#L1041-L1045`; `G/crates/gpui_platform_windows/src/platform.rs#L972-L974` |
| Context menus | Drawn by the app, or gpui-component `NativeMenu` on macOS and Windows. | §6 |
| File dialogs | Yes. Linux through `xdg-desktop-portal` (`ashpd`), Windows `IFileOpenDialog`, macOS `NSOpenPanel`. The Linux docs say to install a portal backend with a file chooser. | `G/docs/src/platforms/linux.md#L68`; `G/crates/gpui_platform_windows/src/platform.rs#L1638` |
| Files dropped in or dragged out | Drop in: yes (`FileDropEvent`, `ExternalPaths`). Drag out: macOS, Wayland and now Windows. | `G/RELEASE_NOTES.md` Unreleased #316 and #323 |
| Clipboard | Text, image and file entries (`ClipboardEntry::{String, Image, ExternalPaths}`), plus the X11/Wayland primary selection. | `platform.rs#L3373-L3380` |
| System tray | Not in GPUI. | No tray API in `Platform` |
| Single instance | Not in GPUI. | — |
| File associations and URL scheme | `register_url_scheme` returns "unimplemented" on Linux and Windows. `on_open_urls` stores a callback on Windows, but no Windows code calls it. Files passed on the command line are ours to read. | `linux/platform.rs#L1159-L1161`; `windows/platform.rs#L810-L812`, `#L1159-L1161` |
| High DPI and mixed DPI | Windows handles `WM_DPICHANGED`. Wayland binds fractional scale. X11 has one scale for the whole connection, from `Xft.dpi`. macOS has one scale per screen. | `G/crates/gpui_platform_windows/src/events.rs#L107`; `G/crates/gpui_platform_linux/src/linux/x11/client.rs#L482` |
| Window state | `WindowBounds::{Windowed, Maximized, Fullscreen}` carries the restore size. Saving it is the app's job. | `platform.rs#L2986-L2994` |
| Open a URL, reveal in folder | `open_url`, `reveal_path`, `open_with_system`. | `Platform` trait |
| Credentials | `write_credentials`, `read_credentials` and `delete_credentials`. `oo7` (Secret Service) on Linux. | `linux/platform.rs#L1077-L1110` |
| Embedded web view (Q1124) | `gpui-webview` (wry) on macOS, Windows and Linux X11/XWayland. Its release notes don't list native Wayland. | gpui-component release notes v0.8.0 |

## 8. Testing

**Verdict: fits.**

- **Test contexts.**
  - `#[gpui::test]` gives a `TestAppContext`.
  - `VisualTestContext::from_window` gives `&mut Window` and `&mut App` for rendered elements.
  - Both run on GPUI's test platform with no desktop window. (`G/docs/src/concepts/testing.md`)
- **Deterministic time and scheduling.**
  - `run_until_parked`, `executor().advance_clock(d)` and executor timers.
  - "Parking forbidden" catches real I/O.
  - Since the Unreleased #288, the profiler and hang detector read the test clock too. (`testing.md`; `G/RELEASE_NOTES.md`)
- **Seeds.** `SEED` and `ITERATIONS` rerun random task orders. `#[gpui::property_test]` uses proptest with shrinking. (`testing.md`)
- **Input.**
  - `simulate_click`, `simulate_keystrokes`, `simulate_input` and `simulate_mouse_*`.
  - Resize, scale factor, appearance, displays, path prompts and `simulate_accessibility_activation`. (`G/crates/gpui/src/app/test_context.rs`, `G/crates/gpui/src/app/visual_test_context.rs`)
  - "These helpers simulate input inside GPUI. They don't exercise native input or screen-reader integration." (`testing.md`)
  - `simulate_input` sends one keystroke per character. (`test_context.rs#L668-L679`)
  - There's no IME composition helper, and the test window's `update_ime_position` is a no-op (`G/crates/gpui/src/platform/test/window.rs#L770`). An IME test would call the element's `EntityInputHandler::replace_and_mark_text_in_range` directly.
- **Leak checks.** `leak_detector_snapshot` and `assert_no_new_leaks`, with the `leak-detection` feature.
- **Pixels without a window.**
  - `gpui_platform::current_headless_renderer()` returns Metal, wgpu or D3D11 headless renderers. (`G/crates/gpui_platform/src/gpui_platform.rs#L109-L121`, **v0.3.0 too**)
  - Windows without a GPU get WARP.
  - On Linux CI, GPUI installs `mesa-vulkan-drivers` (lavapipe). (`G/.github/workflows/platform.yml#L61`)
  - GPUI's own CI runs `cargo nextest` on Ubuntu, macOS and Windows runners. (`G/.github/workflows/native.yml`)
- **gpui-component.**
  - Its tests render real components in headless windows. (`GC/README.md#L40`)
  - Its `driver` feature drives real windows from a script or a socket for checks. (`GC/crates/kit/Cargo.toml` features; `GC/docs/DRIVER.md`)
- **How Zed tests.** Zed's own suites were not read. GPUI's harness is the one Zed's code uses, and the GPUI docs above describe it.

## 9. Qt facility → Rust replacement

**Verdict: fits with work.** Versions and licences are from crates.io on 2026-12-10. The FSF lists CC0, MPL-2.0, Apache-2.0 and WTFPL as GPL-3-compatible.

| Qt facility | Recommended | Licence | Maturity (crates.io) | Notes |
|---|---|---|---|---|
| QSettings / ini | `serde` + `toml` 1.2.3; paths from `directories` 6.0.0 | MIT OR Apache-2.0 | `toml` 1.27 billion downloads | Our settings are TOML already (`settings.toml`, `src/app/include/hikari/app/user_folder.h:32`). Use `rust-ini` 0.21.3 (MIT) only to import old `.ini` once (Q1113). |
| QProcess | `std::process` on a GPUI background task, or `async-process` 2.6.0 | Apache-2.0 OR MIT | 179 M | GPUI isn't Tokio-based. smol-family crates fit its executor. |
| QFileSystemWatcher | `notify` 9.0.0 + `notify-debouncer-full` 0.8.0 | CC0-1.0; MIT OR Apache-2.0 | 223 M | — |
| QNetworkAccessManager, updater | `ureq` 3.6.0 on a background task. Keep our minisign check with `minisign-verify` 0.3.2 | MIT OR Apache-2.0; MIT | 305 M; 27 M | `reqwest` 0.13.5 needs a Tokio runtime beside GPUI's executor. GPUI's `gpui_http_client` is only a trait with no backend (`G/crates/http_client/Cargo.toml`). |
| QtMultimedia, low-latency audio | `cpal` 0.18.2 for output, `rubato` 5.1.0 for resampling | Apache-2.0; MIT OR Apache-2.0 | 33 M; 18 M | `rodio` 0.23.0 sits on cpal for simple playback. The waveform editor wants cpal directly. PortAudio is in `vcpkg.json` today and would go. |
| QLocalSocket, single instance | `interprocess` 2.4.11 (local sockets: Unix sockets and Windows named pipes) | 0BSD OR Apache-2.0 | 20 M | `single-instance` 0.3.3 was last released in 2021. Build the lock and forward-args on `interprocess`. |
| QTranslator → Fluent | `fluent-bundle` 0.16.0, `fluent-fallback` 0.7.2, `fluent-langneg` 0.13.1, `unic-langid` 0.9.6 | Apache-2.0 OR MIT | 28 M; 0.6 M | `fluent-fallback` is little used (584 k downloads). The `.ts` → `.ftl` conversion is one-off (Q1115). |
| QTimer, event loop | GPUI's own executors: `cx.background_executor().timer(d)`, `cx.spawn`, `background_spawn` | Apache-2.0 | — | GPUI brings its executor (`async-task`, `gpui_scheduler`). On Linux it runs on `calloop` 0.14 (`G/crates/gpui_platform_linux/Cargo.toml#L81`). |
| QImage, image codecs | `image` 0.25.10 | MIT OR Apache-2.0 | 288 M | GPUI already depends on it for `RenderImage` frames. |
| SVG | `resvg` 0.51.0 (pinned in `rust/Cargo.toml`) | Apache-2.0 OR MIT | 49 M | GPUI's `paint_svg` exists, but our icon cache already uses resvg. |
| Crash reports, minidumps | `crash-handler` 0.8.1 + `minidumper` 0.11.0, out of process | MIT OR Apache-2.0 | 5.7 M; 4.5 M | Upload to our current error tracker. `sentry` 0.49.6 (MIT) only if we change service. |
| Lua scripting | `mlua` 0.12.3, feature `luajit` | MIT | 10 M | ADR 0038 keeps LuaJIT behind our C layer so a Lua error never unwinds through Rust. Whether mlua's `luajit` mode meets that on Windows x64 needs a spike. |
| Hunspell | Our own small C layer + bridge over Hunspell (kept by Q1126). `hunspell-rs` 0.4.0 is from 2022. | Hunspell: GPL/LGPL/MPL tri-licence; `hunspell-rs` Apache-2.0 | 0.26 M | `spellbook` 0.4.2 (MPL-2.0, Helix) is a pure-Rust Hunspell-compatible checker, if the owner ever drops the C library. |
| Font enumeration | `fontique` 0.14.0 (fontconfig, DirectWrite and CoreText back ends), or `fontdb` 0.24.0 | Apache-2.0 OR MIT; MIT | 9.3 M; 56 M | GPUI's text system already lists names (`all_font_names`). Renderer-verified subtitle fonts ([ADR 0007](../adr/0007-renderer-verified-subtitle-fonts.md)) need libass/fontconfig's view, which fontconfig gives (kept by Q1126). |
| libass (our fork) | Our own bridge crate, as ADR 0038 and ADR 0039 require. `libass-sys` 0.1.2 is from 2020. | libass: ISC | — | Hand-written C layer with opaque handles. |
| FFmpeg, FFMS2 | Keep `hikari-ffms2-bridge` and the media helper process (ADR 0039, Q1122) | ours | — | `ffmpeg-next` 9.1.0 (WTFPL) and `rsmpeg` 0.18.0 (MIT) exist, but FFMS2 stays. |
| Discord RPC | `discord-rich-presence` 1.1.0 | MIT | 0.9 M | — |
| Keyring, secrets | GPUI's `write_credentials` / `read_credentials`, or `keyring` 4.2.0 | Apache-2.0; MIT OR Apache-2.0 | 48 M | Replaces `qtkeychain`. |
| Open URL, reveal in folder | GPUI `open_url`, `reveal_path`, `open_with_system`; `opener` 0.9.0 outside the UI | Apache-2.0; MIT OR Apache-2.0 | 49 M | — |
| Other `vcpkg.json` entries | `chardetng` 1.0.0 for `uchardet`; `icu_segmenter` 2.4.0 (Unicode-3.0) for ICU and `boost-locale`; `pcre2` 0.2.11 (Unlicense OR MIT) over the kept PCRE2 | — | — | Not studied in depth. |

## 10. Risks and spike order

**Recommendations.**

### Risks, most serious first

1. **Video has no way through GPUI except the BGRA atlas.**
   - There's no custom shader and no external-texture primitive on Linux or Windows (§3).
   - Shipping means carrying a fork of three renderers, or landing an upstream primitive.
   - A fork collides with Q1116's tag pin and with weekly upstream churn.
2. **Two GPUIs.** Released gpui-component 0.13 uses `gpui-pre` 0.3.16, while official GPUI is 0.3.0. Only gpui-component's `main` uses the official one (§6). Until a gpui-component release pins `gpui =0.3.0`, we either track its git `main` or build our own widgets.
3. **Docking parity.** There are no floating panels and no multi-window docking (§6). ADR 0017's floating panels, ADR 0020's per-tab layouts and ADR 0032's side bars either need our own work on `gpui-base::dock` or an owner-approved drop (Q1111).
4. **Framework churn.**
   - The standalone repo is one day old, with one release and no MSRV promise.
   - Its Unreleased notes already break APIs (§1), and gpui-component bumps a minor version every week.
   - Each GPUI upgrade is a migration.
5. **IME gaps.** Windows has IMM32 without TSF, and X11 has only XIM (§4). Japanese and Korean input is core for our users. It needs testing with Microsoft IME, Mozc and fcitx5 before we commit.
6. **The no-duplicates rule.** GPUI alone brings 39 duplicate versions (§1). `cargo-deny` needs a reviewed list of exceptions, or the rule changes.
7. **Platform holes we own.** Tray, single instance, URL and file association on Linux and Windows, and the Windows `on_open_urls` that is never called (§7).
8. **Accessibility depth.** Roles and names are there, but grid, table and live-region behaviour per platform is unmeasured (§5).

### Spike order

Each step is time-boxed, and it stops if it fails.

1. **Video frame (first, as Q1127 says).**
   - Show FFMS2 frames in a GPUI window on AlmaLinux 9 (X11 and Wayland) and Windows 11. Do it two ways:
     - (a) the stock `paint_image` path, measuring CPU, frame time and memory at 1080p/24, 1080p/60 and 4K/30;
     - (b) a forked YUV primitive in the wgpu and D3D11 renderers.
   - The result decides fork, upstream, or both.
2. **libass overlay on the frame**, at the same frame rates, through path (a) or (b).
3. **Grid at 100k lines.** A virtual list or our own painted element, with variable text, selection and scrolling. Measure against the current perf reference ([ADR 0011](../adr/0011-performance-reference-contract.md)).
4. **IME and text.**
   - Japanese and Korean input in a GPUI text field and in a gpui-component editor, under Wayland (Hyprland), X11 and Windows.
   - Render Arabic, Thai and Tamil lines with mixed fonts and colours.
5. **Docking.** A `gpui-base::dock` layout with left, right and bottom docks, saved and restored. Try one floating panel as its own window to size the gap.
6. **Audio waveform.** Draw with paths or quads from Rust peaks, and play through cpal with the cursor synced to the clock.
7. **Build and policy.**
   - Tag pin plus `cargo fetch --locked` / `--frozen` offline build on the AlmaLinux 9 floor and MSVC.
   - `cargo-deny` with GPUI's graph.
   - A size budget against today's `hikarisub`.
8. **Accessibility pass.** Orca and Narrator on the spike windows.

## Not checked

- No GPUI code was built or run. Every finding comes from reading source and docs.
- Zed's own UI tests weren't read.
- Hyprland, AlmaLinux 9 and Windows 10 weren't run. Their fit is inferred from the protocols and APIs above.
- The GitHub API was unavailable (HTTP 503), so release pages and repo dates come from git history and crates.io.
