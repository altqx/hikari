# Spike: Japanese and Korean input, and other scripts (#1877)

Phase 0 spike for owner decision Q1142: evaluate Japanese and Korean IME input (composition, candidate window positioning, commit, and cancel) across Linux Wayland, Linux X11, and Windows in both a plain GPUI text field (`EntityInputHandler`) and `gpui-component`'s editors (`Input` and `Editor`), and verify multi-script mixed-font / mixed-colour rendering for Arabic, Hebrew, Thai, Tamil, Japanese, and Korean on GPUI `0.3.0`.

Spiked 2026-12-10. Sections 1–6 record facts, primary-source findings, and measured results. Section 7 holds Phase 1 recommendations and Windows TSF sizing.

## Summary

| Platform | Verdict | Basis |
|---|---|---|
| Linux Wayland (`zwp_text_input_v3`) | **GO** | Verified live in an isolated Arch container (**headless sway / pixman / lavapipe**, `fcitx5 5.1.25` + `mozc 3.35.6354` + `hangul 5.1.11`, `llvmpipe`, `software=true`). Plain GPUI, `gpui-component` `Input`, and `gpui-component` `Editor` all pass preedit, clause selection, candidate popup placement below the caret (including past `Editor`'s gutter), commit, and cancel. Brief Hyprland spot-check goes in the owner window. |
| Linux X11 (`zed-xim`) | **GO with patch** | Verified live under `vx11` (`Xvfb` + isolated `fcitx5 5.1.25` + `mozc` + `hangul`) on hardware NVIDIA Vulkan (`NVIDIA GeForce GTX 1070 Ti`, `software=false`). All 3 inputs pass preedit, candidate popup placement, commit, and cancel once XIM connects. Requires patch [gpui-0.3.0-x11-xim-handshake-and-spot-location.patch](gpui-0.3.0-x11-xim-handshake-and-spot-location.patch) for a confirmed startup handshake race (`x11/client.rs:861,872`) and suppressed `SpotLocation` updates while composing (`x11/client.rs:284`). |
| Windows 11 (`IMM32` + CUAS) | **GO for Korean; provisional for Japanese (owner window)** | Built with MSVC (`244s`) and run on Windows 11 Pro `10.0.26200` (**software/WARP** D3D11). Microsoft Korean IME (`IMEKR` + `imkrhjd.dll`) passes across all 3 inputs: Hangul preedit, commit, modern Win11 Hanja candidate popup (`RCTRL`) placed directly below the active syllable (including past `Editor`'s gutter), `Enter` commit (`한글 韓`), and `Escape`+`BackSpace` cancel. Microsoft Japanese IME (`IMEJP`) could not run in the offline VM (`Language.Basic~~~ja-JP~0.0.1.0` `NotPresent`, no `imjp15k.dic`) and stays on the owner desktop window; TSF work is sized in Section 7 in case Japanese IME needs it. |
| Multi-script mixed-run rendering | **GO with patch** | Arabic, Hebrew, Thai, Tamil, Japanese, Korean, and a single-font Latin fallback line all shape with **0 `.notdef`** on both Linux (`cosmic-text 0.19.0` + `harfrust`) and Windows (`DirectWrite`). Requires patch [gpui-0.3.0-text-system-bidi-decoration-runs.patch](gpui-0.3.0-text-system-bidi-decoration-runs.patch) for a confirmed GPUI `0.3.0` bidi decoration bug (`gpui/src/text_system/line.rs:633-785,795-938`) that miscolours runs and misplaces underlines on mixed RTL/LTR lines on both OSes. |

## 1. Sources, pins, and crates

- **Spike branch (not merged):** `spike/ime` commit `9ea85e523`, standalone Cargo workspace in `spikes/ime/`.
- **GPUI:** `gpui = "=0.3.0"`, `gpui_platform = "=0.3.0"` from crates.io (`v0.3.0`, commit `531fd5df2f7fb9c6f8406f885c5254dfa5755ba9`, features `font-kit`, `wayland`, `x11`, `runtime_shaders`).
- **gpui-component:** `https://github.com/longbridge/gpui-component` `main` at approved commit `38686fcff7d9c1224bfe327c2cf4c4c9d9bd337f` (2026-12-10, depends on official `gpui = "=0.3.0"`, single GPUI runtime).
- **Resolved graph & licences (`cargo metadata --offline --locked`):** 753 packages in `spikes/ime/Cargo.lock` (752 third-party packages + `hikari-spike-ime`). Every resolved third-party package carries a GPL-3.0-or-later-compatible licence (MIT, Apache-2.0, Unicode-3.0, Zlib, Unlicense, BSD-2/3-Clause, ISC, MPL-2.0, 0BSD, CC0-1.0, NCSA, BSL-1.0, LGPL-2.1-or-later; one `Apache-2.0 OR GPL-2.0-only` taken under Apache-2.0).

Direct dependencies and key text/IME transitive crates in `spikes/ime/Cargo.lock`:

| Crate | Resolved version | Role | Licence |
|---|---|---|---|
| `gpui` | `0.3.0` | Core UI, `EntityInputHandler`, `ShapedLine` | `Apache-2.0` |
| `gpui_platform` | `0.3.0` | Platform dispatch (`wayland`, `x11`, Windows) | `Apache-2.0` |
| `gpui-component` | `0.13.0` (`@38686fcf`) | `Input`, `Editor`, `Root` | `Apache-2.0` |
| `gpui-base` | `0.13.0` (`@38686fcf`) | Shared `InputBaseState` (`EntityInputHandler`) | `Apache-2.0` |
| `gpui-kit-assets` | `0.13.0` (`@38686fcf`) | Component icons/assets | `Apache-2.0` |
| `gpui-component-macros` | `0.13.0` (`@38686fcf`) | Proc macros for `gpui-component` | `Apache-2.0` |
| `gpui_platform_linux` | `0.3.0` | Wayland `zwp_text_input_v3` and X11 XIM | `Apache-2.0` |
| `gpui_platform_windows` | `0.3.0` | Windows IMM32 + DirectWrite | `Apache-2.0` |
| `gpui_renderer_wgpu` | `0.3.0` | `CosmicTextSystem` shaper and wgpu renderer | `Apache-2.0` |
| `gpui_renderer_d3d11` | `0.3.0` | D3D11 renderer and `gpu_specs()` | `Apache-2.0` |
| `zed-xim` | `0.3.0` | X11 XIM client | `MIT` |
| `cosmic-text` | `0.19.0` | Linux text shaping and font fallback | `MIT OR Apache-2.0` |
| `harfrust` | `0.5.2`, `0.12.0` | OpenType shaping (two versions in GPUI graph) | `MIT` |
| `unicode-bidi` | `0.3.18` | Unicode Bidirectional Algorithm | `MIT OR Apache-2.0` |
| `wayland-protocols` | `0.32.13` | `zwp_text_input_v3` bindings | `MIT` |

## 2. What was tried

1. **Spike app (`spikes/ime/src/{main,plain_input,scripts,log}.rs`):**
   - Single GPUI window wrapped in `gpui_component::Root` logging `window.gpu_specs()`, environment, and structured IME callbacks (`SPIKE_IME_LOG`):
     - **Panel 1 (`PlainImeInput`):** custom focusable text field implementing `EntityInputHandler` directly (`replace_text_in_range`, `replace_and_mark_text_in_range`, `marked_text_range`, `unmark_text`, `bounds_for_range`, `selected_text_range`), painting marked text with an underline and highlight tint, and logging every callback, UTF-16 range, and cursor rect.
     - **Panel 2a (`gpui-component` `Input` / `InputState`):** single-line component input subscribed to `InputEvent`.
     - **Panel 2b (`gpui-component` `Editor` / `EditorState`):** multi-line component editor with line-number gutter (`96px` height) subscribed to `InputEvent`.
     - **Panel 3 (`scripts.rs`):** 7 lines shaped through `window.text_system().shape_line(...)` with distinct font families, weights/styles, underline, and per-run colours: Arabic (RTL + joining + embedded `HikariSub 2026`), Hebrew (RTL + niqqud + embedded `ASS v4+`), Thai (stacked combining tone marks), Tamil (Indic conjuncts and vowel reordering), Japanese (Kanji/Hiragana/Katakana), Korean (Hangul), and a 7th single-font Latin fallback line containing all 6 scripts (`DejaVu Sans` on Linux, `Consolas` on Windows).
   - Hotkeys `F1`/`F2`/`F3` switch focus across the 3 inputs, `F4` clears all fields, `F5` dumps full state snapshots, `Ctrl-Q` exits (`Escape` is deliberately unbound so IMEs consume it for cancel).
2. **Linux X11 (`vx11`, `out/ime-harness/run-x11.sh`):**
   - Private `Xvfb` (`:100`/`:101`), private `dbus-run-session`, private `XDG_RUNTIME_DIR` and `XDG_CONFIG_HOME`, isolated `fcitx5 5.1.25` (`--disable=wayland,waylandim`, `UseOnTheSpot=True`, `XMODIFIERS=@im=fcitx`), `fcitx5-mozc 3.35.6354.2`, and `fcitx5-hangul 5.1.11`.
   - Tested Mozc (`nihongo` → `Space` convert → `Space` open candidate list → `Return` commit; `kanji` → 2×`Space` → 2×`Escape` cancel) and Hangul (`gksrmf` → `Space` commit `"한글 "`; `rk` → `BackSpace` → `Escape` decomposition) across all 3 inputs, with `import` screenshots and `fcitx5` XIM traces.
3. **Linux Wayland (`spikes/ime/wayland-container/`, headless sway / pixman / lavapipe):**
   - Host `Hyprland 0.57.2` (Aquamarine) cannot start standalone headless without a DRM/Wayland session (`CBackend::create()` aborts), and nesting under `gamescope --backend headless` did not expose a Hyprland socket.
   - Ran an isolated Arch `podman` container (`--memory 4g`, `--network=none`, host binary bind-mounted `:ro`, zero host sockets) running `sway` (`WLR_BACKENDS=headless`, `WLR_RENDERER=pixman`, `WLR_LIBINPUT_NO_DEVICES=1`), lavapipe Vulkan (`VK_ICD_FILENAMES=/usr/share/vulkan/icd.d/lvp_icd.x86_64.json`), persistent virtual keyboard (`wtype -k Shift_L -s 90000` so `wl_seat` retains `WL_SEAT_CAPABILITY_KEYBOARD`), isolated `dbus-run-session`, and `fcitx5 5.1.25` (`--disable=xcb,xim`, native `zwp_input_method_v2` + `zwp_text_input_v3`).
   - Ran the exact same Mozc + Hangul matrix across all 3 inputs with `grim` screenshots, then removed the container and image.
4. **Windows 11 (`spikes/ime/winix/winix-ime.yaml`, `out/win-ime-kr.py`, software/WARP):**
   - Synced `spike/ime` into Winix workspace `spike-ime`, built `spikes/ime` with MSVC (`cargo build --locked`), enabled `ko-KR` (and probed `ja-JP`), launched `hikari-spike-ime.exe` on the Win11 desktop, drove virtual-key sequences (`winix ui keys`, avoiding `KEYEVENTF_UNICODE` which bypasses IME), captured screenshots across all 3 inputs, restored `en-US`, deleted `C:\Winix\work\spike-ime`, and released the lease.

## 3. Machines, adapters, and build numbers

| Environment | Machine / OS | GPU adapter (`window.gpu_specs()`) | Build / runtime notes |
|---|---|---|---|
| Linux X11 (`vx11`) | AMD Ryzen 5 5600 (6C/12T), 31 GiB RAM, Linux `7.3.6-16-omarchy`, Rust `1.100.1` | `NVIDIA GeForce GTX 1070 Ti`, driver `NVIDIA (580.196.11)`, `is_software_emulated: false` (**hardware**) | Cold build `4m32s` (peak `4.1G`) + incremental link `28s` (peak `2.8G`); `out/cargo/ui2` = `4.7G`, debug binary `778M`. X11 run (`hk-ui2-ime-x11-v4`): `38.3s`, peak RSS `352M`. |
| Linux Wayland (**headless sway / pixman / lavapipe**) | Same host, isolated Arch `podman` (`--memory 4g`, `--network=none`) | `llvmpipe (LLVM 23.1.5, 256 bits)`, driver `Mesa 26.3.1-arch1.3`, `is_software_emulated: true` (**software**) | Image build `2m08s` (peak `3.3G`, later removed). Wayland run (`hk-ui2-wl-run2`): `46.1s`, peak RSS `86.8M`. |
| Windows 11 (**software/WARP**) | Winix VM (6 vCPU, 12 GiB RAM), Windows 11 Pro `10.0.26200`, Rust `1.100.1` | `Microsoft Basic Render Driver`, driver `Unknown Vendor (ID: 0x1414) (10.0.26100.9818)`, GPUI reported `is_software_emulated: false` (**software/WARP**; see Bug 3) | MSVC debug build `244s` (`4m04s`). Interactive Korean IME + Hanja run: `48s`. |

## 4. IME results

### Linux Wayland (`zwp_text_input_v3`, headless sway / pixman / lavapipe)

`fcitx5` bound `zwp_input_method_manager_v2` and `zwp_virtual_keyboard_manager_v1` (`Using Wayland native input method protocol: 1`), and GPUI bound `zwp_text_input_v3`.

| Input | Mozc preedit | Mozc candidate popup | Mozc commit | Mozc cancel (2×`Escape`) | Hangul compose + commit | Hangul `BackSpace` + `Escape` |
|---|---|---|---|---|---|---|
| Plain GPUI (`EntityInputHandler`) | PASS (`ｎ→に→…→にほんご→日本語→ニホンゴ`, `sel_utf16=Some(0..4)` clause highlight) | PASS (directly below `ニホンゴ`) | PASS (`"ニホンゴ"`, `marked=None`) | PASS (`replace_text_in_range(Some(4..7), "")` → `"ニホンゴ"`) | PASS (`ㅎ→하→한`, `ㄱ→그→글` → `"한글 "`) | PASS (`가→ㄱ` → `"한글 ㄱ"`) |
| `gpui-component` `Input` | PASS (underlined inline) | PASS (directly below `日本語`) | PASS (`"日本語"`) | PASS (restores `"日本語"`) | PASS (`"한글 "`) | PASS (`"한글 ㄱ"`) |
| `gpui-component` `Editor` | PASS (underlined inline) | PASS (directly below `ニホンゴ`, offset past gutter) | PASS (`"ニホンゴ"`) | PASS (restores `"ニホンゴ"`) | PASS (`"한글 "`) | PASS (`"한글 ㄱ"`) |

Source audit note (`gpui_platform_linux-0.3.0/src/linux/wayland/client.rs:2285-2371`):
- GPUI updates `set_cursor_rectangle` immediately after `Done` during composition (`client.rs:2352-2359`), so Wayland tracks caret movement live during preedit.
- Single-byte ASCII `CommitString` is routed through `PlatformInput::KeyDown` (`client.rs:2315-2324`) while multi-byte CJK commits go through `ImeInput::InsertText`.
- `zwp_text_input_v3::Event::DeleteSurroundingText` is ignored (`_ => {}` at `client.rs:2368`), which does not affect Mozc or Hangul basic flows.

### Linux X11 (`zed-xim`, `vx11` on hardware NVIDIA)

| Input | Mozc preedit | Mozc candidate popup | Mozc commit | Mozc cancel (2×`Escape`) | Hangul compose + commit | Hangul `BackSpace` + `Escape` |
|---|---|---|---|---|---|---|
| Plain GPUI (`EntityInputHandler`) | PASS (`ｎ→に→…→ニホンゴ`, underlined + highlighted) | PASS (directly below Panel 1; anchored at preedit start — see Bug 1) | PASS (`"ニホンゴ"`) | PASS (`kanji→かんじ→漢字→かんじ→""` → `"ニホンゴ"`) | PASS (`"한글 "`) | PASS (`"한글 ㄱ"`) |
| `gpui-component` `Input` | PASS | PASS (directly below `日本語`) | PASS (`"日本語"`) | PASS (restores `"日本語"`) | PASS (`"한글 "`) | PASS (`"한글 ㄱ"`) |
| `gpui-component` `Editor` | PASS | PASS (directly below `ニホンゴ`, offset past gutter) | PASS (`"ニホンゴ"`) | PASS (restores `"ニホンゴ"`) | PASS (`"한글 "`) | PASS (`"한글 ㄱ"`) |

Note on X11 preedit feedback: `gpui_platform_linux-0.3.0/src/linux/x11/xim_handler.rs:118-131` discards `xim::Feedback` attributes (`_feedbacks`), so XIM sends `sel_utf16=None` during conversion instead of clause selection ranges (unlike Wayland `zwp_text_input_v3`).

### Windows 11 (`IMM32` + CUAS, software/WARP)

| Input | Microsoft Korean IME (`IMEKR` + `imkrhjd.dll`) | Microsoft Japanese IME (`IMEJP`) |
|---|---|---|
| Plain GPUI (`EntityInputHandler`) | **PASS:** Hangul `ㅎ→하→한`, `ㄱ→그→글` → `"한글 "`; `RCTRL` opens modern Win11 Hanja candidate popup directly below `한` (`bounds_for_range` fired on `WM_IME_STARTCOMPOSITION` at `rect=(71.5, 142.0)`); `Enter` commits `"한글 韓"`; `Escape` + `BackSpace` cancels cleanly. | **Owner window:** `Language.Basic~~~ja-JP~0.0.1.0` is `NotPresent` on the offline VM (`C:\Windows\IME\IMEJP\DICTS` lacks `imjp15k.dic`; Windows toasted `"Japanese IME is not ready yet"`). |
| `gpui-component` `Input` | **PASS:** `"한글 "`, Hanja candidate popup directly below `한`, `Enter` commits `"한글 韓"`, `Escape` + `BackSpace` cancels cleanly. | **Owner window** (same offline FoD absence). |
| `gpui-component` `Editor` | **PASS:** `"한글 "`, Hanja candidate popup directly below `한` (offset past line-number gutter), `Enter` commits `"한글 韓"`, `Escape` + `BackSpace` cancels cleanly. | **Owner window** (same offline FoD absence). |

Source audit of `gpui_platform_windows-0.3.0/src/events.rs:649-777`:
- GPUI handles `WM_IME_STARTCOMPOSITION` (`ImmSetCompositionWindow(CFS_POINT)` + `ImmSetCandidateWindow(CFS_CANDIDATEPOS)`) and `WM_IME_COMPOSITION` (`GCS_RESULTSTR`, `GCS_COMPSTR`, `GCS_CURSORPOS`), and toggles IMM via `ImmAssociateContextEx`.
- On Windows 11, CUAS (Cicero Unaware Application Support) bridges modern TSF-based Microsoft IMEs to IMM32, which is why modern Win11 Korean Hangul + Hanja candidate positioning worked without TSF.
- What GPUI's IMM32 layer does **not** handle: `GCS_COMPATTR` / `GCS_COMPCLAUSE` (clause-level Japanese conversion underline attributes), `WM_IME_REQUEST` (`IMR_RECONVERTSTRING`), `WM_IME_ENDCOMPOSITION`, and native TSF (`ITextStoreACP`, touch keyboard / dictation / inline text suggestions).

## 5. Multi-script mixed-run rendering

All 7 rows shaped with **0 `.notdef`** glyphs on every platform:

| Row | Linux (`cosmic-text 0.19.0`, `NVIDIA` / `llvmpipe`) | Windows 11 (`DirectWrite`, software/WARP) | Visual check |
|---|---|---|---|
| Arabic (`مرحباً بالعالم HikariSub 2026 الترجمة العربية الجميلة`) | `64` glyphs, `0` `.notdef`, `452.6px`, RTL paragraph order | `53` glyphs, `0` `.notdef`, `485.2px`, LTR paragraph order | Cursive joining and mixed fonts/colours render crisply; **Linux green underline on 3rd run draws across the wrong half of the line and overshoots right** (Bug 2). |
| Hebrew (`שָׁלוֹם עוֹלָם ASS v4+ כתוביות בעברית`) | `37` glyphs, `0` `.notdef`, `338.5px`, RTL paragraph order | `34` glyphs, `0` `.notdef`, `329.2px`, LTR paragraph order | Niqqud marks attach cleanly; mixed fonts/colours correct. |
| Thai (`ภาษาไทยทดสอบ สวัสดีครับ ผู้หญิงญี่ปุ่นน้ำแข็ง`) | `46` glyphs, `0` `.notdef`, `418.0px` | `46` glyphs, `0` `.notdef`, `384.0px` | Stacked tone marks and above/below vowels render cleanly in 3 distinct fonts/colours. |
| Tamil (`தமிழ் மொழி வணக்கம் உலகம் கொக்குக் கூட்டங்கள்`) | `35` glyphs, `0` `.notdef`, `574.1px` | `42` glyphs, `0` `.notdef`, `611.5px` | Vowel reordering (`மொ`, `கொ`, `கூ`) and conjuncts shape cleanly. |
| Japanese (`日本語入力 ひらがな・カタカナ 変換テスト 123`) | `25` glyphs, `0` `.notdef`, `448.8px` | `25` glyphs, `0` `.notdef`, `385.1px` | Mixed bold/serif/italic + underline render cleanly. |
| Korean (`한국어 입력 한글 조합 테스트 자막 편집 456`) | `26` glyphs, `0` `.notdef`, `385.9px` | `26` glyphs, `0` `.notdef`, `417.5px` | Mixed sans/serif/bold render cleanly. |
| Fallback (single Latin font, all 6 scripts) | `33` glyphs (`7` font IDs), `0` `.notdef`, `348.9px` | `30` glyphs (`6` font IDs), `0` `.notdef`, `393.0px` | Automatic fallback resolves every script with 0 tofu; **both OSes miscolour runs due to Bug 2** (Linux: `ไทย தமிழ் 日本語` take `한국어`'s orange; Windows: `العربية` takes `עברית`'s purple). |

Platform difference to note: `cosmic-text` on Linux infers RTL paragraph direction when a line begins with Arabic or Hebrew, whereas GPUI's DirectWrite wrapper lays lines out with LTR reading direction (`DWRITE_READING_DIRECTION_LEFT_TO_RIGHT`), keeping RTL ordering only inside each RTL run.

## 6. GPUI `0.3.0` bugs found (with local patches)

No issues or PRs were filed upstream (waits for the owner).

### Bug 1: X11 XIM startup handshake race and suppressed `SpotLocation` updates while composing

- **Location:** `gpui_platform_linux-0.3.0/src/linux/x11/client.rs:284,861,872`.
- **Repro:** Start an X11 GPUI window under `fcitx5` (`XMODIFIERS=@im=fcitx`) and trigger `FocusIn` or `FocusOut` while `XIM_CONNECT` → `XIM_OPEN` is still in flight (reproduced in `hk-ui2-ime-x11-v3`). `enable_ime()` (`client.rs:861`) sends `XIM_CREATE_IC` and `reset_ime()` (`client.rs:872`) sends `XIM_RESET_IC` without checking `xim_handler.connected`, sending `im_id=0, ic_id=0` before `XIM_OPEN` and permanently wedging XIM (`fcitx5-remote` stays `0`) for that window's lifetime. Separately, `update_ime_position()` (`client.rs:284`) returns early whenever `state.composing` is true, so `SpotLocation` never tracks caret movement during an active composition.
- **Patch:** [gpui-0.3.0-x11-xim-handshake-and-spot-location.patch](gpui-0.3.0-x11-xim-handshake-and-spot-location.patch) (dry-run verified against `gpui_platform_linux 0.3.0`). Gates `update_ime_position`, `enable_ime`, and `reset_ime` on `xim_handler.connected` and drops the `state.composing` early return in `update_ime_position`.

### Bug 2: Bidi `decoration_runs` miscolouring and RTL underline/background overshoot

- **Location:** `gpui-0.3.0/src/text_system/line.rs:633-785` (`paint_line`) and `line.rs:795-938` (`paint_line_background`).
- **Repro:** Render a single `ShapedLine` combining RTL and LTR runs with distinct colours or an underline on an RTL run (Panel 3 rows 1 and 7 in `spikes/ime/src/scripts.rs`).
- **Cause:** Both functions walk `decoration_runs` with a forward-only iterator (`if glyph.index >= run_end`) and compute underline/strikethrough/background widths assuming left-to-right monotonic `glyph_origin.x` ending at `first_glyph_x + layout.width`.
  - When bidi reordering visits a higher byte-index glyph before a lower one (Linux Fallback row: `한국어` advances `run_end` past `ไทย`/`தமிழ்`/`日本語`; Windows Fallback row: `עברית` advances `run_end` past `العربية`), lower-index glyphs inherit the wrong run's colour.
  - When an RTL run has an underline (Linux Arabic row 3rd run `الترجمة العربية الجميلة`, logical glyphs emitted right-to-left from `x ≈ 190px` down to `0px`), `underline_start.x` is anchored at `190px` and closed at `first_glyph_x + layout.width` (`~904px`), drawing across `HikariSub 2026 مرحباً بالعالم` and extending past the right edge of the line.
- **Patch:** [gpui-0.3.0-text-system-bidi-decoration-runs.patch](gpui-0.3.0-text-system-bidi-decoration-runs.patch) (dry-run verified against `gpui 0.3.0`). Replaces the forward-only iterator with prefix-summed `DecorationRunLookup` (O(1) fast path + O(log R) `partition_point` fallback by `glyph.index`) and flushes underlines, strikethroughs, and backgrounds per visual line using sorted visual `[left_x, right_x]` glyph spans.

### Bug 3: Windows `gpu_specs().is_software_emulated` misses WARP (`Microsoft Basic Render Driver`)

- **Location:** `gpui_renderer_d3d11-0.3.0/src/directx_renderer.rs:914`.
- **Observation:** On Windows 11 under `Microsoft Basic Display Adapter`, `GetDesc1()` returned `Microsoft Basic Render Driver` (`VendorId = 0x1414`), but `gpu_specs()` reported `is_software_emulated: false` because it only checks `DXGI_ADAPTER_FLAG_SOFTWARE` without also flagging Microsoft's WARP adapter (`VendorId == 0x1414 && DeviceId == 0x8C`). Minor; worth fixing in `altqx/gpui` so telemetry and diagnostics accurately identify WARP.

## 7. Recommendations, owner window, and TSF sizing

### Owner window (two quick manual checks before locking Phase 1 Windows/Hyprland details)

1. **Windows 11 Microsoft Japanese IME (`IMEJP`) by hand:** run `hikari-spike-ime.exe` on a Windows desktop with `ja-JP` installed and test multi-clause Japanese conversion (`nihongonyuuryoku` → `Space` → `Right`/`Left` clause movement → `Return` commit, and `Escape` cancel) in Panel 1, Panel 2a, and Panel 2b. Confirm candidate window tracking and decide whether IMM32+CUAS is sufficient for beta.7 or triggers TSF work below.
2. **Live Hyprland `0.57.2` spot-check:** run `hikari-spike-ime` on the owner's Hyprland session with `fcitx5` + `mozc` and `hangul` for 2 minutes to confirm Hyprland's `zwp_text_input_v3` matches the verified `headless sway / pixman / lavapipe` results.

### What Phase 1 should build

1. **Carry both patches in `altqx/gpui`:** apply `gpui-0.3.0-x11-xim-handshake-and-spot-location.patch` and `gpui-0.3.0-text-system-bidi-decoration-runs.patch` alongside VD's YUV patch and QW's Windows floating-owner patch.
2. **Use `gpui-component`'s `Input` / `Textarea` / `Editor` for standard text fields, and custom `EntityInputHandler` where ASS syntax highlighting, spell underlines, or inline editing is needed** (such as the subtitle edit box and grid cells). Any plain GPUI `EntityInputHandler` must call `window.invalidate_character_coordinates()` in `paint` whenever its focused caret/anchor moves (after updating its stored layout and bounds) so X11 XIM `SpotLocation` and Wayland `set_cursor_rectangle` track the caret while composing. Do **not** build direct IBus or Fcitx D-Bus frontends (matches Q1142): Wayland `zwp_text_input_v3` and patched X11 XIM already cover `fcitx5` + `mozc` + `hangul`.
3. **Keep `libass` for video subtitle rendering; use patched `gpui` `ShapedLine` for the grid and styled UI text.** If consistent RTL paragraph base direction across Linux and Windows is needed in the subtitle grid, inspect/align GPUI's DirectWrite reading direction or pass explicit Unicode bidi isolates (`U+2066`–`U+2069`) for RTL lines.
4. **Do not build TSF in Phase 1 unless the owner desktop check fails Microsoft Japanese IME.**

### Windows TSF fork sizing (if Japanese IME fails under IMM32+CUAS, or for Phase 2 polish)

- **Lightweight IMM32 enhancement (if only clause underlines or reconversion are missing):** parse `GCS_COMPATTR` / `GCS_COMPCLAUSE` in `gpui_platform_windows/src/events.rs:handle_ime_composition_inner`, expose clause segments or active-clause selection range through `replace_and_mark_text_in_range`, and handle `WM_IME_REQUEST` (`IMR_RECONVERTSTRING`). Size: **~150–250 LOC, 2–3 days**.
- **Full TSF replacement in `altqx/gpui` (if CUAS breaks Japanese candidate positioning or composition on Win11):** implement COM `ITfThreadMgr` / `ITfDocumentMgr` / `ITfContext` lifecycle per window, `ITextStoreACP` (document lock queue, `GetText`, `SetText`, `GetSelection`, `SetSelection`, `GetTextExt` backed by `EntityInputHandler`), `ITfContextOwnerCompositionSink` (`OnStartComposition`/`OnUpdateComposition`/`OnEndComposition`), and disable IMM32 on the HWND. Requires COM implementation boilerplate (`windows-implement`) in `gpui_platform_windows`. Size: **~800–1200 LOC, 1–2 weeks**, plus manual Win11 QA across Microsoft Japanese, Korean, and Chinese IMEs.
