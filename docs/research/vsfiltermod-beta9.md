# VSFilterMod Beta 9 Research & Seam Design (#2348, #2528)

Checked on 2026-12-25.

Primary sources inspected:
- `altqx/VSFilterMod` `main` (`v1.4.0-hikari.1`, commit `017279b32dd85fc3e3ae849dc7467dcfe897bbed`)
- `altqx/VSFilterMod` tag `r5.3.1-hikari.2` (commit `e51456f11faf46dddf0539242716483b703cded9`, legacy GDI/MFC DirectShow filter)
- `Masaiki/VSFilterMod` tag `r5.3.1` (commit `effb5a7a5e1aa34dc8023cd03e66acc7f6527bc1`)
- `cgyihai/VSFilterMod` tag `v1.4.0` (`740cfa75149d7befb63d313e694bd38425c2e94e`, exact fork ancestor of `altqx/VSFilterMod` `main`), plus `v1.18.0` (`3f0437176e0ebc862cdb9930aba8ffdec89d02e7`) and `v1.50.0` (`028313d7a45c68c9282c372b07294444db1aead5`)
- `altqx/hikari` `main` (`b014e6fada`): `src/vsfiltermod-sys/src/lib.rs`, `src/vsfiltermod/src/lib.rs`, `winix.yaml`, `tools/winix/msvc.ps1`, and GitHub issues #2329, #2348, #2528.

---

## Executive Summary

1. **#2348 (DirectShow filter on FreeType core):**
   - `altqx/VSFilterMod` `main` builds with **Meson + Ninja** (`meson.build`), not CMake, and compiles `src/compat/` on Windows too — unconditionally defining global-namespace replacements for `CString`/`CStringA`/`CStringW`, `CAtlArray`/`CAtlList`/`CAtlMap`, `CPoint`/`CSize`/`CRect`, `CCritSec`/`CAutoLock`, `CAutoPtr`/`CAutoVectorPtr`, `POSITION`, `SubPicDesc`, `MSP_*`, `Explode`/`Implode`/`UTF8To16`/`UTF16To8`, and `WToT`/`AToW`. Every one of those collides with Windows ATL/MFC/DirectShow `BaseClasses`/`dsutil`/`ISubPic.h`.
   - The clean seam is a **strict TU wall**: an opaque C-linkage/POD boundary header `src/dshow/vsfm_dshow_core.h` implemented in a single bridge TU `src/dshow/vsfm_dshow_core.cpp` (compiled in the core static library with `src/compat/`), while the DirectShow filter, `BaseClasses`, `CBaseVideoFilter`, `CSubPicQueue`, `CMemSubPic`, `CSubtitleInputPin`, and minimal Win32 property page compile in a separate static library that **never** sees `src/compat/`, `src/subtitles/`, or `src/font/`.
   - **Three critical primary-source traps caught early:**
     1. **MKV embedded fonts:** `src/font/font_provider_dwrite.cpp:318-323` resolves fonts exclusively via `IDWriteLocalFontFileLoader`, which cannot see fonts installed in GDI by LAV Splitter (`AddFontMemResourceEx`). `CSubtitleInputPin::CompleteConnect` must enumerate `IDSMResourceBag` for **both** PNG images (`\1img`–`\4img`) **and** font attachments (`.ttf`/`.otf`/`.ttc`/`.otc` or font MIME types) and forward fonts across the seam into `vsfm::FontEngine::Get().AddMemoryFont()`.
     2. **Modern DirectShow video formats:** `r5.3.1-hikari.2/src/subpic/MemSubPic.cpp` already supports `MSP_NV12`, `MSP_P010`, and `MSP_P016` (the default formats LAV Video Decoder negotiates in MPC-BE/MPC-HC on Windows 11), whereas `main/src/subpic/mem_subpic.cpp` dropped them. The DirectShow side must preserve NV12/P010/P016 (plus YV12/IYUV/YUY2/RGB32/RGB24) in its `CMemSubPic` / `CBaseVideoFilter` path.
     3. **Unified DLL & zero-MFC DirectShow:** Because Windows filesystems are case-insensitive, `vsfiltermod.dll` and `VSFilterMod.dll` cannot coexist in the same release archive. Dropping MFC (`CWinApp`/`CWnd`/`afxwin.h`) in favour of pure Win32 (`RegGetValueW`/`RegSetKeyValueW`, `BaseClasses` `CBasePropertyPage` with Win32 dialog APIs, WRL/ATL COM smart pointers, and `DllMain` -> `DllEntryPoint`) avoids MFC static-CRT/ARM64 toolchain failures on GitHub Actions `windows-11-arm` and lets a single self-contained `vsfiltermod.dll` export CSRI, AviSynth+, VapourSynth, and DirectShow COM cleanly. (No DX7/DX9 subpic allocators are needed: `CDirectVobSubFilter` in `r5.3.1-hikari.2` uses only `CMemSubPicAllocator`.)
   - **Embedded VobSub:** `CVobSubFile` is already back on `main` (`8be1b05`), but `CVobSubStream` (MKV `MEDIASUBTYPE_VOBSUB` packet stream) was not yet restored and must be ported into `src/subtitles/VobSubFile.{h,cpp}` (without COM) behind the seam.

2. **#2528 (Speed & Memory Pass):**
   - **Primary upstream comparison baseline:** `cgyihai/VSFilterMod` `v1.4.0` (`740cfa75`, exact fork ancestor, runs on both Linux and Windows), alongside `altqx/VSFilterMod` `v1.4.0-hikari.1` (`017279b3`), `Masaiki/VSFilterMod` `r5.3.1` (`effb5a7a`, Windows GDI baseline), and `cgyihai/VSFilterMod` `v1.18.0` (`3f043717`, which added patch `m026` perf work) / `v1.50.0` (`028313d7`).
   - **Highest-leverage bottlenecks confirmed in `altqx/VSFilterMod` `main` source code:**
     1. **`FontEngine` weak-ptr cache bug (`src/font/font_engine.cpp:1192`):** `m_impl->cache` stores `std::weak_ptr<FontFace>`, while `CMyFont` is stack-allocated inside `CWord::CWord`, `CText::CText`, and `CText::CreatePath`. Every word opens (`FontProvider::Match` + `FT_New_Memory_Face` + `SetupSize`) and destroys (`FT_Done_Face`) its `FT_Face` **three times** with zero cross-word or cross-frame cache hits, and there is no glyph advance/outline cache.
     2. **Quadratic algorithms in parser & cache sweep:** `CSimpleTextSubtitle::CreateSegments()` (`src/subtitles/STS.cpp:2923-2927`) linearly scans `m_segments` per event (`O(N * M)` on load); `CRenderedTextSubtitle::Render()` (`src/subtitles/RTS.cpp:3212-3228`) restarts iteration after every `RemoveKey()` into `CAtlMap::Unlink()` (`src/compat/atlcoll_compat.h:381-391`), which itself does a linear scan (`O(N^2)` eviction); `GetSubtitle()` slices `str = str.Mid(i)` in a loop (`O(L^2)`); `ParseSSATag()` chains ~50 substring `cmd.Find()` scans and heap-allocates `CStringW` per tag.
     3. **Unbounded outline widening & per-word heap churn (`src/subtitles/Rasterizer.cpp`):** `CreateWidenedRegion()` performs `2*ry + 1` heap-allocating `_OverlapRegion()` calls per word; `DeleteOutlines()` is never called anywhere; `CClipper` keeps `mpOverlayBuffer` and `mOutline` alive after building its full-frame `BYTE[w*h]` `m_pAlphaMask` (2 MiB per 1080p event).
     4. **Blur & `\be` (`src/subtitles/SeparableFilter.h`, `Rasterizer.cpp:825-872`):** `SeparableFilterY` walks column-major with cache misses and a hardware integer divide per pixel; `#pragma omp parallel for` is inactive (no `-fopenmp`/`/openmp`); `\be` allocates and `memcpy`s a full temporary overlay buffer on every pass.
     5. **Image fill (`\1img`–`\4img`) & gradients (`\1vc`/`\1va`) (`STS.cpp:3881-3959`, `Rasterizer.cpp:1132-1325`):** `Draw_Grad_*` copies `MOD_GRADIENT` (including 4 `MOD_PNGIMAGE` + 4 `CString`) by value per draw call and invokes cross-TU `getmixcolor()` **even when pixel coverage is 0**, executing two 64-bit `%` divisions or double divisions per pixel.
     6. **Alpha compositing & full-frame scans (`Rasterizer.cpp:891-1325`, `csriapi.cpp:181-212`, `mem_subpic.cpp`, `bdnxml_writer.cpp:447`):** Skipping `alpha == 0` in `pixmix`/`pixmix2` is algebraically bit-identical; `pixmix`/`pixmix2` vectorize cleanly to bit-exact 16-bit SSE2/AVX2/NEON; `LaySurfaceOverBgra` currently scans the entire frame instead of `rendered_bbox`; `bdnxml_writer` clears the whole canvas instead of the previous bbox.
   - **Wave 2 parallelism:** #2348 owns `src/dshow/`, `src/subtitles/VobSubFile.{h,cpp}` (`CVobSubStream` addition), `meson_options.txt`, `meson.build` (DirectShow targets), and `.github/workflows/ci.yml` (MSVC DirectShow + test steps). #2528 owns `src/font/`, `src/subtitles/{STS,RTS,Rasterizer,SeparableFilter}.*`, `src/compat/atlcoll_compat.h`, `src/subpic/mem_subpic.cpp`, `src/vsfilter/csriapi.cpp`, `src/bdnxml/bdnxml_writer.cpp`, and `tests/bench/`. Freezing `src/dshow/vsfm_dshow_core.h` upfront prevents merge conflicts between both tracks.

---

## 1. Current Integration in `altqx/hikari` & Winix Environment

### 1.1 How `altqx/hikari` consumes `altqx/VSFilterMod`

From `altqx/hikari` `main` (`b014e6fada`):
- `src/vsfiltermod-sys/src/lib.rs:11-16`: dynamically loads `vsfiltermod.dll` (Windows), `vsfiltermod.dylib` (macOS), or `vsfiltermod.so` (Linux) via `libloading` at runtime.
- `src/vsfiltermod-sys/src/lib.rs:134-160`: resolves `vsfm_hikari_abi` (must be `>= 1`), `csri_renderer_default`, `csri_open_mem`, `csri_request_fmt`, `csri_close`, `vsfm_render_native`, and `vsfm_add_memory_font`.
- `src/vsfiltermod/src/lib.rs:24-39`: searches `HIKARI_VSFILTERMOD`, then `<exe dir>/Csri/vsfiltermod.dll`, then `<exe dir>/vsfiltermod.dll`.
- `src/vsfiltermod/src/lib.rs:172-222`: drives `vsfm_render_native` on a reusable premultiplied-BGR inverted-alpha surface (`0xFF000000` transparent), clears only the returned `NativeRect`, and converts only the visible intersection with the render window into premultiplied RGBA8.
- **Implication for #2348 and #2528:**
  - The exported C symbols (`csri_*`, `vsfm_hikari_abi`, `vsfm_render_native`, `vsfm_add_memory_font`) and their semantics (`vsfm_hikari_abi() >= 1`, straight-alpha `CSRI_F_BGRA`, static CRT `/MT` with zero external runtime DLLs on Windows) **must remain intact** in `vsfiltermod.dll`.
  - Any `DllMain` added for DirectShow COM support must be lightweight and safe when `HikariSub.exe` loads `Csri/vsfiltermod.dll` via `LoadLibraryW` (no MFC `CWinApp` initialization, no GDI/USER32 calls inside `DllMain`).

### 1.2 Winix VM workflow (`winix.yaml`, `tools/winix/`)

- `winix` is installed on the host (`/home/altq/.local/bin/winix`).
- `winix.yaml:1-13`: targets the `windows-dev` Windows 11 x64 image (6 vCPU, 12 GiB RAM, 180 GiB disk, 2 virtual displays, `audio: none`), and `tools/winix/msvc.ps1:1-10` initializes the Visual Studio x64 environment via `vswhere.exe` + `vcvars64.bat`.
- Per the `winix` skill:
  - Always acquire a lease (`winix lease acquire --owner <you> --wait`) when sharing the VM, and use an isolated workspace (`--workspace vsfm-dshow` / `--workspace vsfm-perf`) so parallel packs never overwrite each other's synced trees.
  - Admin operations such as `regsvr32` go through an explicit `elevated: true` task in a project `winix.yaml` (never interactive UAC prompts).
  - GUI verification of MPC-BE / MPC-HC uses `winix ui launch`, `winix ui windows`, `winix ui tree`, `winix ui keys`, and `winix ui screenshot`, with `winix debug pe` to verify DLL exports/imports and `winix debug dumps` / `winix debug analyze` if a crash occurs.

---

## 2. #2348: DirectShow Filter Seam Design

### 2.1 Exact Header & Type Collision Map

On `altqx/VSFilterMod` `main` (`017279b3`), `src/compat/vsfm_compat.h` is included by every core header (`STS.h`, `RTS.h`, `Rasterizer.h`, `VobSubFile.h`, `mem_subpic.h`, `sub_source.h`). Even under `_WIN32`, `src/compat/` defines its own global-namespace symbols that directly clash with Windows ATL, MFC, DirectShow `BaseClasses`, `dsutil`, and `ISubPic.h` from `r5.3.1-hikari.2`:

| Symbol / Macro | New Core (`main/src/compat/`) | Legacy DirectShow (`r5.3.1-hikari.2`) | Collision Mechanism |
| --- | --- | --- | --- |
| `CStringA`, `CStringW`, `CString` | `cstring_compat.h:460-462` (`typedef vsfm::CStringT<...>`, backed by `std::basic_string`) | `<atlstr.h>` / `<afxwin.h>` (`ATL::CStringT`, single-pointer `CStringData*`) | Hard redefinition (`C2371`); ABI incompatible (`sizeof`, layout, `Format` varargs) |
| `POSITION` | `atlcoll_compat.h:26` (`typedef void* POSITION;`) | `BaseClasses/wxlist.h` & `<afx.h>` / `<atlcoll.h>` (`struct __POSITION {} *POSITION;`) | Hard redefinition (`C2371`: `void*` vs `__POSITION*`) |
| `CAtlArray`, `CAtlList`, `CAtlMap`, `CElementTraits`, `CStringElementTraits` | `atlcoll_compat.h:32-398` (global namespace; `std::vector` / intrusive list / `std::map`) | `<atlcoll.h>` (`ATL::CAtlArray`, `ATL::CAtlList`, `ATL::CAtlMap`, `ATL::CElementTraits`, pulled into global namespace via `using namespace ATL` or `afx`) | Hard redefinition & ODR violation; different template parameter counts (`CAtlArray<E>` vs `CAtlArray<E, ETraits>`) |
| `CPoint`, `CSize`, `CRect` | `atltypes_compat.h:20-171` (global namespace, derives from `POINT`/`SIZE`/`RECT`) | `<atltypes.h>` / `<afxwin.h>` (`CPoint`, `CSize`, `CRect`) | Hard redefinition (`C2011`) |
| `CCritSec`, `CAutoLock` | `sync_compat.h:12-36` (`std::recursive_mutex`) | `BaseClasses/wxutil.h` (`CRITICAL_SECTION` + debug lock tracking) | Hard redefinition (`C2011`) & incompatible binary layout (`BaseClasses` methods expect Win32 `CCritSec*`) |
| `CAutoPtr`, `CAutoVectorPtr` | `tchar_compat.h:90-136` (global namespace) | `<atlbase.h>` (`ATL::CAutoPtr`, `ATL::CAutoVectorPtr`) | Ambiguous symbol (`C2872`) / redefinition |
| `SubPicDesc`, `MSP_*` enum | `subpic_desc.h:15-39` (`#pragma pack(push, 1)`) | `src/subpic/ISubPic.h:28-39`, `src/subpic/MemSubPic.h:26` | Hard redefinition (`C2011`, `C2365`) |
| `Explode`, `ExplodeMin`, `Implode`, `UTF8To16`, `UTF16To8` | `text_compat.h:35-92` (returns/takes compat `CString`/`CAtlList`) | `src/dsutil/text.h`, `src/dsutil/DSUtil.h:106-107` (returns/takes ATL/MFC `CString`/`CAtlList`) | Ambiguous overload / redefinition |
| `WToT`, `TToW`, `WToA`, `AToW`, `TToA`, `AToT` | `tchar_compat.h:21-27` (returns compat `CStringW`/`CStringA`) | `src/dsutil/text.h` | Redefinition with incompatible return types |
| `DNew`, `ASSERT`, `VERIFY`, `TRACE`, `countof` | `platform.h:205-221`, `tchar_compat.h:14` | `BaseClasses/wxdebug.h`, `<afx.h>`, `SharedInclude.h` | Macro redefinition warnings/conflicts (`ASSERT` in `BaseClasses` calls `DbgAssert`) |
| `IDirectVobSub2` | N/A | `src/vsfilter/IDirectVobSub.h:21,291-300` (`#include "..\subtitles\STS.h"`, exposes `STSStyle*`, `CSimpleTextSubtitle::EPARCompensationType*`) | Direct leak of core C++ types (`STSStyle` contains compat `CString` + `MOD_PNGIMAGE` + `libpng`!) into a public COM interface header |
| `WIN32_LEAN_AND_MEAN` / `NOMINMAX` | `meson.build:28` adds `-DWIN32_LEAN_AND_MEAN -DNOMINMAX` project-wide | `BaseClasses/streams.h`, `DirectVobSubPropPage` (`commdlg.h`, `shellapi.h`, `ole2.h`), `DSUtil` (`min`/`max` macros) | `WIN32_LEAN_AND_MEAN` omits `<ole2.h>`, `<commdlg.h>`, `<mmsystem.h>` unless explicitly included; `NOMINMAX` breaks any legacy `min`/`max` calls in `BaseClasses`/`dsutil` |
| `cpp_visibility=hidden` & `/fp:precise` | `meson.build:13-55`: strict `/fp:precise`, `-ffp-contract=off`, `/utf-8` | `r5.3.1-hikari.2/VSFilter.vcxproj:135`: `/fp:fast` (`FloatingPointModel=Fast`) | **Never** compile the core with `/fp:fast` — it breaks cross-platform determinism (`det_float.h`). The core static library must keep `/fp:precise` and `/utf-8`. |

**Critical finding on `IDirectVobSub2` (`r5.3.1-hikari.2/src/vsfilter/IDirectVobSub.h:280-303`):**
- `IDirectVobSub` (`{EBE1FB08-3957-47ca-AF13-5827E5442E56}`) uses **only** Win32/COM plain types (`WCHAR*`, `int`, `bool`, `void*`, `COLORREF`, `NORMALIZEDRECT`, `HWND`). It has zero dependency on `STS.h`.
- `IDirectVobSub2` (`{AB52FC9C-2415-4dca-BC1C-8DCC2EAE8150}`) only needs `STS.h` for two methods: `get/put_TextSettings(STSStyle*)` (used only by the removed MFC `StyleEditorDialog`) and `get/put_AspectRatioSettings(EPARCompensationType*)` (just a 4-value `enum`).
- In the new DirectShow side, `IDirectVobSub.h` removes `#include "..\subtitles\STS.h"`, declares `enum VsfmPARCompensationType` (same 4 values `0..3`), and replaces `STSStyle*` in `IDirectVobSub2`'s vtable slot with `void*` returning `E_NOTIMPL` (preserving exact COM vtable layout and `IID_IDirectVobSub2` compatibility for `AdviseSubClock`, `get_Forced`/`put_Forced`, and `get/put_AspectRatioSettings`, which MPC-BE/MPC-HC and `CDirectVobSubFilter2` use!).

### 2.2 Opaque Boundary Design: `src/dshow/vsfm_dshow_core.h`

The seam consists of exactly two files:
- **`src/dshow/vsfm_dshow_core.h`** — pure C-compatible / POD C++17 header. Includes **only** `<stddef.h>`, `<stdint.h>`, and `<wchar.h>`. Zero `<windows.h>`, zero ATL/MFC, zero `vsfm_compat.h`, zero `BaseClasses`. Safe to include from **both** worlds.
- **`src/dshow/vsfm_dshow_core.cpp`** — compiled as part of the core static library (`vsfm_core`), with access to `src/compat/vsfm_compat.h`, `src/subtitles/RTS.h`, `src/subtitles/VobSubFile.h`, and `src/font/font_engine.h`. Wraps every entry point in `NoThrow(...)` (same pattern as `src/vsfilter/csriapi.cpp:74-78`) so no C++ exception can ever unwind across the seam into COM/DirectShow.

#### Concrete Header Contract (`src/dshow/vsfm_dshow_core.h`)

```c
#pragma once

#include <stddef.h>
#include <stdint.h>
#include <wchar.h>

#ifdef __cplusplus
extern "C" {
#endif

/* Opaque subtitle source: wraps CRenderedTextSubtitle, CVobSubFile, or CVobSubStream. */
typedef struct VsfmCoreSub VsfmCoreSub;

typedef enum VsfmCoreKind {
    VSFM_CORE_NONE          = 0,
    VSFM_CORE_TEXT_FILE     = 1, /* CRenderedTextSubtitle opened from disk */
    VSFM_CORE_TEXT_STREAM   = 2, /* CRenderedTextSubtitle driven by embedded MKV/AVI packets */
    VSFM_CORE_VOBSUB_FILE   = 3, /* CVobSubFile (.idx + .sub) */
    VSFM_CORE_VOBSUB_STREAM = 4, /* CVobSubStream (MKV MEDIASUBTYPE_VOBSUB) */
} VsfmCoreKind;

typedef enum VsfmCoreYccMatrix {
    VSFM_YCC_MATRIX_BT601  = 0,
    VSFM_YCC_MATRIX_BT709  = 1,
    VSFM_YCC_MATRIX_BT2020 = 2,
    VSFM_YCC_MATRIX_AUTO   = 3,
} VsfmCoreYccMatrix;

typedef enum VsfmCoreYccRange {
    VSFM_YCC_RANGE_PC   = 0,
    VSFM_YCC_RANGE_TV   = 1,
    VSFM_YCC_RANGE_AUTO = 2,
} VsfmCoreYccRange;

typedef enum VsfmCoreParComp {
    VSFM_PAR_DISABLED      = 0,
    VSFM_PAR_DOWNSCALE     = 1,
    VSFM_PAR_UPSCALE       = 2,
    VSFM_PAR_ACCURATE_SIZE = 3,
} VsfmCoreParComp;

typedef struct VsfmCoreRect {
    int32_t left;
    int32_t top;
    int32_t right;
    int32_t bottom;
} VsfmCoreRect;

/* Plain POD mirror of SubPicDesc (src/compat/subpic_desc.h:22-38).
 * Core always renders 32-bit premultiplied BGRA with inverted alpha (0xFF000000 = transparent). */
typedef struct VsfmCoreSubPic {
    int32_t      type;      /* MSP_* value (passed through, core draws 32-bit BGRA) */
    int32_t      w;
    int32_t      h;
    int32_t      bpp;       /* must be 32 */
    int32_t      pitch;     /* bytes per row */
    void*        bits;      /* caller-owned surface, cleared to 0xFF000000 over dirty rect */
    VsfmCoreRect vidrect;   /* active video rectangle within [0,0,w,h] */
} VsfmCoreSubPic;

/* --- Lifecycle & Opening ------------------------------------------------ */

/* Opens any file supported by the core: .idx (VobSub) first, else ASS/SSA/SRT/SUB/SMI/PSB.
 * Returns NULL on failure or if the file has 0 subtitle streams. */
VsfmCoreSub* vsfm_core_open_file(const wchar_t* path, int charset);

/* Opens an in-memory text script (ASS/SSA/SRT) with optional display name and LCID. */
VsfmCoreSub* vsfm_core_open_text_mem(const void* data, size_t len, int charset,
                                     const wchar_t* name, uint32_t lcid);

/* Creates an empty embedded text stream (for MEDIATYPE_Text / MEDIASUBTYPE_UTF8/SSA/ASS/ASS2).
 * `header` / `header_len` may be NULL/0 (e.g. UTF-8 / SRT-in-MKV without CodecPrivate).
 * `sver_hint`: 0 (auto), 4 (SSA), 5 (ASS), 6 (ASS2). */
VsfmCoreSub* vsfm_core_create_text_stream(const void* header, size_t header_len,
                                          int sver_hint, const wchar_t* name, uint32_t lcid);

/* Creates an embedded VobSub stream from MKV CodecPrivate (.idx header text). */
VsfmCoreSub* vsfm_core_create_vobsub_stream(const void* idx_header, size_t len,
                                            const wchar_t* name, uint32_t lcid);

void vsfm_core_destroy(VsfmCoreSub* sub);

VsfmCoreKind vsfm_core_kind(const VsfmCoreSub* sub);

/* Reloads a file-backed source (used by file-change reloader or explicit reload).
 * Returns 1 on success, 0 on failure (or for stream-backed sources). */
int vsfm_core_reload(VsfmCoreSub* sub);

/* --- Container Resources (MKV IDSMResourceBag) -------------------------- */

/* Attaches a PNG image (e.g. MKV attachment) to a text subtitle for \$img tags. */
int vsfm_core_add_attached_image(VsfmCoreSub* sub, const wchar_t* name,
                                 const uint8_t* data, size_t len);

/* Registers an embedded font (.ttf/.otf/.ttc/.otc) with process-wide FontEngine.
 * Required on Windows because DirectWrite cannot see GDI AddFontMemResourceEx fonts. */
int vsfm_core_add_memory_font(const uint8_t* data, size_t len);

/* --- Embedded Stream Events (SubtitleInputPin::Receive / NewSegment) ---- */

typedef enum VsfmCorePacketKind {
    VSFM_PKT_UTF8      = 0, /* MEDIASUBTYPE_UTF8 */
    VSFM_PKT_SSA       = 1, /* MEDIASUBTYPE_SSA / MEDIASUBTYPE_ASS (9 fields) */
    VSFM_PKT_ASS2      = 2, /* MEDIASUBTYPE_ASS2 (10 fields) */
    VSFM_PKT_PLAIN_A   = 3, /* MEDIATYPE_Text ANSI line */
    VSFM_PKT_GAB1      = 4, /* __GAB1__ framed packet */
    VSFM_PKT_GAB2      = 5, /* __GAB2__ framed packet */
    VSFM_PKT_VOBSUB    = 6, /* MEDIASUBTYPE_VOBSUB SPU packet */
} VsfmCorePacketKind;

/* Appends one packet with 100ns DirectShow timestamps [rt_start, rt_stop).
 * Returns 1 if the subtitle state changed and callers should invalidate the queue. */
int vsfm_core_push_packet(VsfmCoreSub* sub, VsfmCorePacketKind kind,
                          int64_t rt_start, int64_t rt_stop,
                          const uint8_t* data, size_t len);

/* Clears buffered stream events on seek (CSubtitleInputPin::NewSegment). */
void vsfm_core_clear_stream(VsfmCoreSub* sub);

/* --- Track / Language Selection & Settings ------------------------------ */

int vsfm_core_get_stream_count(const VsfmCoreSub* sub);
int vsfm_core_get_stream(const VsfmCoreSub* sub);
int vsfm_core_set_stream(VsfmCoreSub* sub, int index); /* 1 on success */

/* Writes NUL-terminated track name into `buf` (up to `buf_chars`, returns required length). */
int vsfm_core_get_stream_info(const VsfmCoreSub* sub, int index,
                              wchar_t* buf, size_t buf_chars, uint32_t* out_lcid);

/* VobSub & text layout controls exposed via IDirectVobSub / minimal property page. */
void vsfm_core_set_vobsub_forced(VsfmCoreSub* sub, int only_forced);
void vsfm_core_set_vobsub_alignment(VsfmCoreSub* sub, int override_align,
                                    int x_perc, int y_perc, int hor, int ver);
void vsfm_core_set_par_compensation(VsfmCoreSub* sub, VsfmCoreParComp mode, double par);

/* YCbCr matrix/range declared by the script (for CMemSubPicAllocator::SetYCbCrMatrix). */
void vsfm_core_get_ycbcr(const VsfmCoreSub* sub, VsfmCoreYccMatrix* out_matrix,
                         VsfmCoreYccRange* out_range);

/* --- ISubPicProvider Iteration & Rendering ------------------------------ */

/* Opaque iteration token (0 == end/none). Valid only while caller holds vsfm_core_lock(). */
typedef uintptr_t VsfmCorePos;

void        vsfm_core_lock(VsfmCoreSub* sub);
void        vsfm_core_unlock(VsfmCoreSub* sub);

VsfmCorePos vsfm_core_get_start_pos(VsfmCoreSub* sub, int64_t rt, double fps);
VsfmCorePos vsfm_core_get_next_pos(VsfmCoreSub* sub, VsfmCorePos pos);
int64_t     vsfm_core_get_start(VsfmCoreSub* sub, VsfmCorePos pos, double fps);
int64_t     vsfm_core_get_stop(VsfmCoreSub* sub, VsfmCorePos pos, double fps);
int         vsfm_core_is_animated(VsfmCoreSub* sub, VsfmCorePos pos);

/* Renders at 100ns timestamp `rt` into `pic`. Writes drawn pixel rectangle to `out_bbox`.
 * Returns 1 if pixels were drawn (S_OK), 0 if nothing visible (S_FALSE), -1 on error. */
int vsfm_core_render(VsfmCoreSub* sub, const VsfmCoreSubPic* pic,
                     int64_t rt, double fps, VsfmCoreRect* out_bbox);

#ifdef __cplusplus
}
#endif
```

#### Why this seam fits the DirectShow filter cleanly

1. **Single COM adapter class (`CCoreSubStream`):** On the DirectShow side, ONE thin COM class (`class CCoreSubStream : public CUnknown, public ISubPicProvider, public ISubStream`) wraps a `VsfmCoreSub*`.
   - `CDirectVobSubFilter` holds `std::vector<CComPtr<CCoreSubStream>>` (or `ISubStream`) instead of downcasting by `CLSID` to `CRenderedTextSubtitle*`, `CVobSubFile*`, or `CVobSubStream*` (`r5.3.1-hikari.2/DirectVobSubFilter.cpp:1530-1595`).
   - `CSubtitleInputPin` calls `vsfm_core_create_text_stream` / `vsfm_core_create_vobsub_stream`, forwards `IDSMResourceBag` PNGs via `vsfm_core_add_attached_image` AND fonts via `vsfm_core_add_memory_font`, forwards packets via `vsfm_core_push_packet`, and clears on `NewSegment` via `vsfm_core_clear_stream`.
   - `ISubPicQueueImpl::RenderTo` (`r5.3.1-hikari.2/ISubPic.cpp:365-397`) calls `ISubPicProvider::Lock/Render/Unlock` -> `CCoreSubStream` -> `vsfm_core_lock/render/unlock`, handing `CMemSubPic`'s 32-bit BGRA buffer directly inside `VsfmCoreSubPic` with **zero extra buffer copies**!
2. **Delay handling:** Subtitle timing (`(rt - 10000LL * delay_ms) * speedMul / speedDiv`) stays in `CDirectVobSubFilter::CalcCurrentTime()` (`r5.3.1-hikari.2/DirectVobSubFilter.cpp:544-548`), applying uniformly to both text and VobSub tracks — matching `r5.3.1-hikari.2` and ensuring delay changes take effect immediately via `m_pSubPicQueue->Invalidate()` without re-parsing.
3. **Thread-safety & ownership contract:**
   - Each `VsfmCoreSub` owns its own internal `CCritSec` (recursive mutex from `src/compat/sync_compat.h`).
   - `vsfm_core_lock` / `vsfm_core_unlock` acquire/release that internal mutex; `CSubPicQueue`'s worker thread holds `vsfm_core_lock` across `GetStartPosition`..`GetStop` and across `Render`, exactly matching `ISubPicProvider::Lock/Unlock`.
   - `vsfm_core_push_packet`, `vsfm_core_clear_stream`, `vsfm_core_set_stream`, `vsfm_core_reload`, `vsfm_core_add_attached_image`, and `vsfm_core_set_*` acquire the internal mutex internally and release it before returning.
   - **Lock-order invariant (deadlock prevention):** `m_csQueueLock` (DirectShow queue lock) may call into `VsfmCoreSub` (acquiring core lock), NEVER the reverse. `CSubtitleInputPin::Receive` MUST call `InvalidateSubtitle()` **after** `vsfm_core_push_packet` has returned (core lock released), preserving the exact invariant documented in `r5.3.1-hikari.2/src/subtitles/SubtitleInputPin.cpp:450`.
   - **Memory ownership:** Every pointer passed into `vsfm_core_*` (`path`, `data`, `name`, `pic->bits`) is borrowed for the duration of the call only; strings returned by `vsfm_core_get_stream_info` write into caller-provided `wchar_t*` buffers so no heap allocation ever crosses the seam or CRT boundary.
   - **Exception firewall:** Every `vsfm_core_*` function catches `...` at the boundary and returns `NULL` / `0` / `-1`.
4. **Embedded VobSub (`CVobSubStream`):** Must be restored in `src/subtitles/VobSubFile.{h,cpp}` on `main` as a plain C++ class inheriting `CVobSubSettings` (mirroring `r5.3.1-hikari.2/src/subtitles/VobSubFile.cpp:2282-2522`, without COM/ATL, using `std::vector<SubPic>` + `CCritSec`). Only ~140 lines of portable C++ — and it also keeps VobSub code unified in `src/subtitles/`.

### 2.3 DirectShow Component Inventory (What Returns, What Stays Out)

From inspecting `r5.3.1-hikari.2/src/`:

| Component | Disposition | Notes |
| --- | --- | --- |
| `src/BaseClasses/` | **Restore (trimmed subset)** | Only the files needed for `CTransformFilter`, `CBaseInputPin`, `CBasePropertyPage`, `CFactoryTemplate`, `DllEntryPoint`, `AMovieDllRegisterServer2`, `CAMThread`, `CMediaType`, `CMemAllocator`, `CUnknown`. Pure Win32/COM, **zero MFC/ATL**. Requires minor MSVC C++17 warning/conformance cleanups (e.g., `register` keyword removal, `auto_ptr` if any, `/permissive` or strict fixes). |
| `src/basevideofilter/BaseVideoFilter.{h,cpp}` | **Restore (de-MFC'd)** | Strip `#include <afx.h>` / `<afxwin.h>` (`stdafx.h:41-42`); only uses `BaseClasses`, `ExtractBIH`/`ExtractDim`/`CopyBuffer` from `dsutil`, and one `CString debug_s` (`BaseVideoFilter.cpp:158`). |
| `src/subpic/ISubPic.{h,cpp}`, `MemSubPic.{h,cpp}` | **Restore (without DX7/DX9)** | Keep `ISubPic`, `ISubPicAllocator`, `ISubPicProvider`, `ISubPicQueue`, `CSubPicQueue`, `CSubPicQueueNoThread`, `CMemSubPic`, `CMemSubPicAllocator` (with **NV12, P010, P016**, YV12, IYUV, YUY2, RGB32, RGB24, RGB16, RGB15 from `r5.3.1-hikari.2/src/subpic/MemSubPic.cpp`, replacing x86 inline `__asm` with the portable SSE2/C paths from `main/src/subpic/mem_subpic.cpp`). **Omit** `DX7SubPic`, `DX9SubPic`, `ISubPicAllocatorPresenter`, `CoordGeom` (`DirectVobSubFilter` never uses them). |
| `src/dsutil/` | **Restore minimal subset only** | Keep only what `DirectVobSubFilter`, `BaseVideoFilter`, `SubtitleInputPin`, and `Copy.cpp` call: `MediaTypes.{h,cpp}`, `MediaTypeEx.{h,cpp}`, `DSMPropertyBag.h` (interface `IDSMResourceBag` IID only), `DSUtil` graph/pin/BIH/ISO6392/file-finder helpers (`ExtractBIH`, `ExtractDim`, `GetPinName`, `FindFilter`, `GetFirstPin`, `ISO6392ToLanguage`, `ISO6392ToLcid`, `GetSubFileNames` from `GFN.{h,cpp}`), `Copy.cpp`, and `vd.cpp` (`BitBltFrom*` / `memsetd`). **Omit** `.asm` YUV tables (use C/SSE2), `NullRenderers`, `HdmvClipInfo`, `H264Nalu`, `FontInstaller` (replaced by `vsfm_core_add_memory_font`). |
| `src/subtitles/SubtitleInputPin.{h,cpp}` -> `src/dshow/SubtitleInputPin.{h,cpp}` | **Rewrite on seam** | Accepts `MEDIATYPE_Text` and `MEDIATYPE_Subtitle` (`UTF8`, `SSA`, `ASS`, `ASS2`, `VOBSUB`). Drops `SSF`, `HDMVSUB`, `DVB_SUBTITLES`. Enumerates `IDSMResourceBag` for **both** PNGs and fonts. |
| `DirectVobSubFilter.{h,cpp}`, `DirectVobSub.{h,cpp}`, `IDirectVobSub.h`, `VSFilter.{h,cpp}` | **Restore & slim down** | Keep `CDirectVobSubFilter` (`{93A22E7A-5091-45ef-BA61-6DA26156A5D0}`), `CDirectVobSubFilter2` (`{9852A670-F845-491b-9BE6-EBD841B8A613}` auto-loader), `IDirectVobSub`, `IDirectVobSub2` (without `STSStyle`), `IAMStreamSelect`, `ISpecifyPropertyPages`, `IFilterVersion`, and the file-reloader thread (`FindFirstChangeNotificationW`). Replace `CWinApp` (`theApp.GetProfile*`) with a 50-line Win32 `HKCU\Software\Gabest\VSFilter` helper and plain `DllMain` -> `DllEntryPoint`. |
| **Minimal Property Page** | **New pure-Win32 `CDVSMinimalPPage`** | Inherits `CBasePropertyPage` (`BaseClasses/cprop.h`) directly with a single dialog template in `src/dshow/vsfm_dshow.rc` (zero MFC `CWnd`/`CEdit`/`CComboBox`/`afxres.h`!). Controls matching #2348 scope: (1) Subtitle file path edit box + Browse (`GetOpenFileNameW`) button, (2) Track / VobSub language dropdown (`IDC_TRACK_COMBO`, populated from `get_LanguageCount`/`get_LanguageName` + `get/put_SelectedLanguage`), (3) Delay (ms) edit/spin control (`get/put_SubtitleTiming`), (4) Enable / Show subtitles checkbox (`get/put_HideSubtitles`), plus "Apply" via standard DirectShow property sheet site (`PROPPAGESTATUS_DIRTY`). |
| **Excluded per #2348** | **Not ported** | `StyleEditorDialog.{h,cpp}`, `systray.{h,cpp}`, `DVSGeneral/Misc/Timing/Zoom/Color/Paths/About` extra property pages, `USF`/`SSF`/`RealText`/`HDMV`/`DVB` parsers, `DX7SubPic`/`DX9SubPic`, `unrar`, `7zr.exe`. |

**Why pure Win32 + WRL/minimal COM instead of MFC:**
1. Every remaining MFC call in `r5.3.1-hikari.2` outside `StyleEditorDialog` and the 7 extra property pages is trivial (`theApp.GetProfileInt/String` -> Win32 `RegGetValueW`/`RegSetKeyValueW`; `CFileGetStatus` -> `GetFileAttributesExW`; `CStringArray`/`CInterfaceList` -> `std::vector<std::wstring>` / `std::vector<ComPtr<...>>`; `CWnd` -> `GetDlgItem`/`SendDlgItemMessageW`).
2. `windows-11-arm` runners and minimal MSVC Build Tools installations frequently omit the optional `Microsoft.VisualStudio.Component.VC.ATLMFC` ARM64 component, whereas Windows SDK (`ole32`, `oleaut32`, `comdlg32`, `winmm`, `strmiids`, `uuid`, `wrl/client.h`) is always present on x86, x64, and ARM64.
3. Static MFC adds ~1.5–2 MiB and pulls in `CWinApp` `DllMain` hooks that can conflict with host processes (`HikariSub.exe`, `aegisub.exe`, VapourSynth, AviSynth+) when loaded as a CSRI plugin.

### 2.4 Build System & MSVC Target Wiring (`meson.build` + CI)

**Primary-source correction:** `altqx/VSFilterMod` `main` uses **Meson + Ninja** (`meson.build`, `meson_options.txt`), not CMake. Adding a parallel CMake build would duplicate the pinned FreeType/libpng subprojects (`subprojects/freetype2.wrap`, `subprojects/libpng.wrap`) and compiler determinism flags (`meson.build:42-77`). DirectShow should be wired directly into `meson.build`.

#### 1. `meson_options.txt` addition
```meson
option('directshow', type : 'feature', value : 'auto',
    description : 'Include the Windows DirectShow filter (DirectVobSub) in vsfiltermod.dll (MSVC only)')
```
(`auto` resolves to enabled when `host_system == 'windows' and cxx.get_id() == 'msvc'`, disabled on Linux/macOS/MinGW unless explicitly requested; MinGW lacks `strmiids`/ATL idioms and is documented in `ci.yml:267` as a non-redistributable build check.)

#### 2. `meson.build` target isolation (enforcing the header wall)

Split the current monolithic `vsfm_src` list into two strictly isolated static libraries linked into the single `vsfiltermod.dll`:

```meson
# 1. Cross-platform FreeType core (compiled with src/compat/, /fp:precise, /utf-8)
vsfm_core_lib = static_library('vsfm_core',
    vsfm_src + (enable_dshow ? files('src/dshow/vsfm_dshow_core.cpp') : []),
    include_directories : inc,
    dependencies : deps,
    gnu_symbol_visibility : 'hidden')

# 2. Windows DirectShow world (NEVER includes src/compat/ or src/subtitles/)
dshow_libs = []
dshow_link_args = []
dshow_deps = []
dshow_rc = []
if enable_dshow
    dshow_inc = include_directories('src/dshow', 'src/dshow/BaseClasses', 'src/dshow/dsutil', 'src/dshow/subpic')

    # BaseClasses needs standard Win32 headers without WIN32_LEAN_AND_MEAN stripping ole2/mmsystem,
    # and suppresses legacy Windows SDK deprecation warnings.
    baseclasses_lib = static_library('vsfm_baseclasses',
        baseclasses_src,
        include_directories : dshow_inc,
        cpp_args : ['/UWIN32_LEAN_AND_MEAN', '/wd4996', '/wd4267', '/wd4244', '/wd4458'],
        override_options : ['warning_level=0'])

    dshow_lib = static_library('vsfm_dshow',
        dshow_filter_src, # DirectVobSubFilter, DirectVobSub, SubtitleInputPin, BaseVideoFilter, ISubPic, MemSubPic, MinimalPPage, Copy, DSUtil subset, VSFilter (DllMain/g_Templates)
        include_directories : dshow_inc,
        cpp_args : ['/UWIN32_LEAN_AND_MEAN', '/wd4996'],
        link_with : [baseclasses_lib])

    dshow_rc = winmod.compile_resources(files('src/dshow/vsfm_dshow.rc'))
    dshow_deps += [
        cxx.find_library('strmiids'),
        cxx.find_library('winmm'),
        cxx.find_library('oleaut32'),
        cxx.find_library('uuid'),
        cxx.find_library('comdlg32'),
        cxx.find_library('advapi32'),
        cxx.find_library('gdi32'),
        cxx.find_library('user32'),
        cxx.find_library('version'),
    ]
    dshow_def = host_cpu == 'x86' ? 'src/dshow/VSFilterMod.def' : 'src/dshow/VSFilterMod64.def'
    dshow_libs += [dshow_lib, baseclasses_lib]
endif
```

And link into `csri_lib`:
- Pass `vs_module_defs : dshow_def` when `enable_dshow` is true. In MSVC `link.exe`, `vs_module_defs` exports the five COM/rundll32 entries (`DllCanUnloadNow PRIVATE`, `DllGetClassObject PRIVATE`, `DllRegisterServer PRIVATE`, `DllUnregisterServer PRIVATE`, `DirectVobSub`), while `__declspec(dllexport)` in `csriapi.cpp`, `avisynth_plugin.cpp`, and `vapoursynth_plugin.cpp` continues exporting all `csri_*`, `vsfm_*`, `AvisynthPluginInit3`, and `VapourSynthPluginInit2` symbols in the same DLL.
- **Important Meson/MSVC detail:** `add_project_arguments('-DWIN32_LEAN_AND_MEAN', ...)` in `meson.build:28` applies to every target unless moved from `add_project_arguments` to `vsfm_core_lib` / non-dshow targets (passing `/UWIN32_LEAN_AND_MEAN` also works, or cleaner: scope `WIN32_LEAN_AND_MEAN` to core targets only).
- **Important export check:** Verify with `dumpbin /exports build/vsfiltermod.dll` in CI that BOTH the CSRI/Hikari symbols AND `DllRegisterServer`/`DllUnregisterServer`/`DllGetClassObject`/`DllCanUnloadNow`/`DirectVobSub` are present, AND verify with `dumpbin /dependents build/vsfiltermod.dll` that no non-OS DLLs (e.g., `VCRUNTIME140.dll`, `MSVCP140.dll`, `mfc140u.dll`) are imported.
- **Filename note:** Because Windows NTFS is case-insensitive, `vsfiltermod.dll` and `VSFilterMod.dll` are the same filename. Keeping `vsfiltermod.dll` (lowercase, matching `meson.build:228`, `hikari-vsfiltermod-sys/src/lib.rs:12`, and existing release archives) works transparently with `regsvr32 vsfiltermod.dll` and `regsvr32 VSFilterMod.dll` alike, while avoiding two conflicting DLLs in the Windows `.zip` archive. If a release note or user expects `VSFilterMod.dll`, clarify in release notes that `vsfiltermod.dll` now includes DirectShow registration again.

#### 3. CI Workflow Additions (`.github/workflows/ci.yml`)

On the three Windows MSVC matrix legs (`windows-x86_64-msvc`, `windows-x86-msvc`, `windows-arm64-msvc`):
1. `meson setup build %SUBPROJECT_ARGS% -Ddirectshow=enabled -Db_vscrt=static_from_buildtype -Dzlib:default_library=static` (fails hard if DirectShow is accidentally disabled).
2. Run the new Meson test `dshow-parity` (headless DirectShow filter graph test — see Section 2.5 below) inside `meson test -C build --print-errorlogs --suite vsfiltermod` on x64 and x86 (and ARM64 where runner supports it).
3. Add a `Check Windows DLL exports & dependencies` step using `dumpbin /exports` and `dumpbin /dependents` on `build/vsfiltermod.dll`:
   - Require `DllRegisterServer`, `DllUnregisterServer`, `DllGetClassObject`, `DllCanUnloadNow`, `DirectVobSub`, `csri_open_mem`, `vsfm_render_native`, `vsfm_add_memory_font`.
   - Forbid `VCRUNTIME`, `MSVCP`, `UCRTBASE` dynamic CRT (or verify only standard OS DLLs: `KERNEL32`, `USER32`, `GDI32`, `ADVAPI32`, `OLE32`, `OLEAUT32`, `COMDLG32`, `WINMM`, `DWRITE`, `VERSION`).
4. Smoke-test COM registration in-process (or `regsvr32 /s build\vsfiltermod.dll && regsvr32 /s /u build\vsfiltermod.dll` on the elevated GitHub Actions Windows runner) and verify `CoCreateInstance(CLSID_DirectVobSubFilter)` + `QueryInterface(IID_IDirectVobSub, IID_IAMStreamSelect, IID_ISpecifyPropertyPages)`.
5. Tagged release (`release` job in `ci.yml:527-573`): automatically attaches the unified `vsfiltermod.dll` inside `vsfiltermod-windows-{x86_64,x86,arm64}-msvc-v*.zip` with `SHA256SUMS`.

### 2.5 Verification Plan: CSRI Byte-Identical + Winix MPC-BE/MPC-HC

#### A. Automated Headless DirectShow-vs-CSRI Byte-Identical Test (`tests/dshow/dshow_parity_test.cpp`)
Runs in CI on Windows MSVC (no display or player required, pure COM in-process):
1. Load `vsfiltermod.dll` via `LoadLibraryW`, obtain `DllGetClassObject`, instantiate `CDirectVobSubFilter` directly via its `IClassFactory` (no registry mutation needed!).
2. Build a minimal in-process DirectShow graph (or drive `CBaseVideoFilter` via a synthetic `CSource` + `NullRenderer` / custom `ISampleGrabber` sink pin) delivering a 640×360 `MEDIASUBTYPE_RGB32` frame filled with `0x202020` (matching `tests/csri/run_cases.py:16`).
3. Call `IDirectVobSub::put_FileName` for every script generated by `tests/csri/make_cases.py` (`text`, `img_path`, `img_offset`, `img_backslash_offset`, `img_offset_spaces`, `img_offset_anim`, `img_attached`, `img_attached_offset`, `img_attached_by_path`, `img_attached_case`, `img_attached_packed`, `graphics_before_styles`, `alpha`).
4. Deliver a sample at `t = 1.0 s` (`rtStart = 10000000`, `rtStop = 10400000`), capture the output `RGB32` buffer (converting bottom-up DIB orientation if `biHeight > 0`), and compare **byte-for-byte** against `csri_render` (`CSRI_F_BGR_`) on the exact same script, size, background (`0x202020`), and timestamp!
5. Also test:
   - **Embedded MKV text stream:** Connect a synthetic `MEDIATYPE_Subtitle` / `MEDIASUBTYPE_ASS` pin with CodecPrivate header + `IDSMResourceBag` holding both an attached PNG and an attached `.ttf` font, push a dialogue packet at `1.0 s`, verify output matches the equivalent file-based CSRI render byte-for-byte.
   - **VobSub file & embedded VobSub stream:** Open the `.idx`/`.sub` generated by `tests/vobsub/make_vobsub.py`, test `get_LanguageCount` / `put_SelectedLanguage` / `put_SubtitleTiming` (delay) / `put_HideSubtitles`, and verify non-empty rendered pixels match the core `CVobSubFile` render; also feed raw SPU packets over a `MEDIASUBTYPE_VOBSUB` pin.
   - **NV12 & P010 smoke:** Deliver NV12 and P010 frames through `CDirectVobSubFilter` and assert non-zero luma/chroma delta inside the subtitle bbox with no out-of-bounds write.

#### B. Winix Windows 11 x64 Live Player Check (`regsvr32` + MPC-BE & MPC-HC)
Executed in Wave 2 inside the Winix `windows-dev` VM (acquiring a lease with `winix lease acquire --owner p8-dshow --wait`, using `--workspace vsfm-dshow`):
1. Build `vsfiltermod.dll` (x64 MSVC) inside Winix via `./tools/winix/msvc.ps1 meson setup/compile`.
2. Run `winix debug pe` on `build/vsfiltermod.dll` to verify x64 PE, exports, and zero external CRT/MFC dependencies.
3. Run an `elevated: true` Winix task to register the filter:
   - `regsvr32 /s <guest-path>\vsfiltermod.dll`
   - Verify HKCR CLSID entries `{93A22E7A-5091-45ef-BA61-6DA26156A5D0}` (`DirectVobSub`) and `{9852A670-F845-491b-9BE6-EBD841B8A613}` (`DirectVobSub (auto-loading version)`).
4. Test in **MPC-BE x64** and **MPC-HC x64** (installing portable zip builds into `C:\tools\mpc-be` and `C:\tools\mpc-hc` if not already present in the VM, configured with External Filter: `DirectVobSub` = Prefer and internal subtitle renderer disabled):
   - Play a test `.mkv` with (a) external `.ass` using `\1img` + `\1vc` + embedded `[Fonts]`, (b) MKV-muxed ASS + MKV font & PNG attachments, and (c) external `.idx`/`.sub` VobSub with 2 language tracks.
   - Open the filter's Property Page from Play → Filters → DirectVobSub; inspect controls via `winix ui tree` and verify file browse, VobSub track switch, delay shift (e.g., `+1000 ms`), and Hide Subtitles checkbox toggle live playback.
   - Capture desktop screenshots via `winix ui screenshot` as verification evidence.
5. Teardown task (`elevated: true`): `regsvr32 /s /u <guest-path>\vsfiltermod.dll` so the shared Winix VM stays clean.

---

## 3. #2528: Speed & Memory Pass Plan

### 3.1 Exact Upstream Comparison Baseline

Because VSFilterMod has two relevant upstreams (the cross-platform FreeType port our fork is based on, and the original Windows GDI fork), benchmarking against **explicit pinned commits** avoids ambiguity:

| Role | Repository & Ref | Commit SHA | Platforms | Why it is measured |
| --- | --- | --- | --- | --- |
| **Primary upstream baseline** | `cgyihai/VSFilterMod` `v1.4.0` | `740cfa75149d7befb63d313e694bd38425c2e94e` | Linux x64, Windows x64 | Exact cross-platform FreeType ancestor of `altqx/VSFilterMod` `main` (`README.md:21`). Apples-to-apples speed & memory comparison on both OSes. |
| **Pre-optimization fork anchor** | `altqx/VSFilterMod` `v1.4.0-hikari.1` | `017279b32dd85fc3e3ae849dc7467dcfe897bbed` | Linux x64, Windows x64 | Current shipped beta.8 release; measures net delta of our #2528 pass. |
| **Classic Windows GDI upstream** | `Masaiki/VSFilterMod` `r5.3.1` | `effb5a7a5e1aa34dc8023cd03e66acc7f6527bc1` | Windows x64 | Classic GDI/SSE2 Windows upstream reference (useful to verify our FreeType core beats GDI upstream too, not only `cgyihai v1.4.0`). |
| **Upstream post-v1.4.0 check** | `cgyihai/VSFilterMod` `v1.18.0` / `v1.50.0` | `3f0437176e` / `028313d7a4` | Linux x64, Windows x64 | `cgyihai` landed a small perf commit (`m026`, 120 net lines across `RTS`/`STS`) in `v1.18.0`. Benchmarking against `v1.50.0` ensures our fork is clearly faster than *current* upstream as well as `v1.4.0`. |

### 3.2 Benchmark Corpus & Measurement Harness

All benchmark scripts must embed their fonts (`[Fonts]`) and PNG textures (`[Graphics]`) so Linux and Windows render identical glyph sets and produce identical pixel digests.

#### Synthetic & Real-World-Pattern Benchmark Suite (`tests/bench/scripts/`)

| Fixture | Workload Pattern | Resolution / Frames | Primary Bottlenecks Stressed |
| --- | --- | --- | --- |
| `01_heavy_karaoke.ass` | 400-line karaoke OP/ED, per-syllable `\kf` + `\t(\fscx\fscy\1c)` + `\bord3\shad2\blur2` | 1920×1080, 300 frames @ 23.976 fps | `FontEngine` face/glyph lookup, `ParseSSATag`, `m_subtitleCache`, `CreateWidenedRegion`, `SeparableFilter`, `Draw_noAlpha_sp_*` |
| `02_fbf_typeset_sign.ass` | 25,000 frame-by-frame (`\pos` + `\frz` + `\org` + `\clip` vector drawings) sign events across 20 seconds | 1920×1080, 240 frames @ 23.976 fps | `CSimpleTextSubtitle::Open` & `CreateSegments` (`O(N*M)`), `m_subtitleCache` eviction (`O(N^2)`), `CClipper` 2 MiB masks, `ScanConvert` |
| `03_heavy_blur_bevel.ass` | 30 simultaneous large signs (`\fs120`, `\bord12`, `\blur8`, `\be6`, `\fsp4`) | 1920×1080, 120 frames @ 23.976 fps | `CreateWidenedRegion` (`ry≈144`), `SeparableFilterX`/`Y`, `\be` multi-pass 3×3 blur, overlay memory peak |
| `04_img_and_grad.ass` | 20 overlapping signs using `\1img`–`\4img` tiled PNGs (animated offsets via `\t`) + `\1vc`/`\1va` 4-corner gradients + `\movevc` | 1920×1080, 180 frames @ 23.976 fps | `MOD_GRADIENT::getmixcolor`, `MOD_GRADIENT` value copies, `Draw_Grad_*`, `MOD_MOVEVC::GetAlphaValue` |
| `05_distort_jitter_frs.ass` | 40 lines combining `\distort`, `\rnd` + `\jitter`, `\frs` rotated CJK/Latin + synthetic bold/italic | 1920×1080, 180 frames @ 23.976 fps | `CWord::Transform`, `EmboldenLikeGdi`, rotated glyph `TextExtent`/`AppendString`, `DetSin`/`DetCos` |
| `06_csri_bgra_live.ass` | Mixed dialogue + sign script rendered through `csri_render(CSRI_F_BGRA)` & `vsfm_render_native` (HikariSub/Aegisub live scrub path) | 1920×1080, 300 frames | `csri_open_mem` re-parse latency, `LaySurfaceOverBgra` full-frame scan, native surface clear |

#### Cross-Platform Measurement Harness (`tests/bench/vsfm_bench.c` + `tests/bench/run_bench.py`)

- **Why a CSRI-driven C harness (`vsfm_bench.c`):** Loads any built `vsfiltermod.{so,dll}` (`cgyihai v1.4.0`, `v1.50.0`, `Masaiki r5.3.1`, `altqx main`, `altqx optimized`) via `dlopen`/`LoadLibrary` and drives the **exact same** `csri_open_file`/`csri_open_mem` + `csri_request_fmt` + `csri_render` loop — eliminating binary-format or `vsfmrender` CLI differences between `Masaiki r5.3.1` (which has no `vsfmrender`) and the cross-platform builds!
- **Metrics recorded per script (1 warmup run + 5 measured runs, reporting median + p95 + min):**
  - `open_ms`: wall time of `csri_open_file` / `csri_open_mem` (measures parser + `CreateSegments`).
  - `render_ms_per_frame` (mean, median, p95, p99) using `CLOCK_MONOTONIC_RAW` (Linux) / `QueryPerformanceCounter` (Windows).
  - `peak_rss_mib`: `getrusage(RUSAGE_SELF).ru_maxrss` (Linux, in KiB -> MiB; run each script in a fresh subprocess so peak RSS is isolated per script) and `GetProcessMemoryInfo().PeakWorkingSetSize` + `PeakPagefileUsage` (Windows).
  - `frame_sha256`: SHA-256 of rendered frame pixels across sampled frames — automatically asserts **0 pixel differences** between `cgyihai v1.4.0` / `v1.4.0-hikari.1` and the optimized build!
- **Deep profiling tools (Wave 2):**
  - Linux: `perf record -g` / `perf stat` (instructions, L1/LLC misses, branch misses), `heaptrack` or `valgrind --tool=massif` for peak heap attribution.
  - Windows (inside Winix): `wpr -start CPU -start Heap` / `wpa` or `xperf`, plus `vsfm_bench.exe` JSON output archived as Winix job artifacts.

### 3.3 Hot-Path Code Audit of `altqx/VSFilterMod` `main` (`017279b3`)

Ordered by expected combined speed + memory payoff, with exact primary-source citations:

#### Priority 1 — Font Face Cache Bug & Glyph/Outline Caching (`src/font/font_engine.cpp`, `src/subtitles/RTS.cpp`)

- **Confirmed bug (`src/font/font_engine.cpp:1192`):**
  `std::map<Key, std::weak_ptr<FontFace>> cache;`
  Because `CMyFont` is constructed as a stack temporary in `CWord::CWord` (`RTS.cpp:89`), `CText::CText` (`RTS.cpp:373`), and `CText::CreatePath` (`RTS.cpp:427`), no strong `shared_ptr<FontFace>` survives between calls. Every single word opens and destroys an `FT_Face` **three times** (`FontProvider::Get().Match()` -> `FT_New_Memory_Face()` -> `SetupSize()` -> `FT_Done_Face()`). On Linux `fontconfig`, `Match()` invokes `FcFontMatch` every time; on Windows `DWriteProvider::Match`, it calls `CreateFontFromLOGFONT` + `GetFiles` + `GetFilePathFromKey` every time!
- **Fix 1a (Strong bounded LRU face cache + provider match cache):**
  - Pin the most recently used `N` faces (e.g., `N = 128`) strongly in an O(1) LRU list (`std::list` + `std::unordered_map`) inside `FontEngine::Impl`, keeping `weak_ptr` only for faces still referenced outside the LRU.
  - Cache `(family, weight, italic, charSet) -> FontMatch` in `FontEngine::Impl` (cleared on `ClearMemoryFonts()` / `AddMemoryFont()` / `AddFontDirectory()`), so even a cache miss on font size (`\t(\fs...)`) skips OS font lookup (`FcFontMatch` / DirectWrite) completely.
  - Cache `CMyFont` handle across `CWord` / `CText` construction instead of constructing `CMyFont` twice back-to-back (`CWord::CWord` then `CText::CText`).
- **Fix 1b (Per-`FontFace` glyph advance & decomposed outline cache):**
  - `FontFace::TextExtent` (`font_engine.cpp:981-1057`) and `FontFace::AppendString` (`font_engine.cpp:1059-1145`) call `FT_Load_Glyph`, `EmboldenLikeGdi` (which heap-allocates `std::vector<FT_Vector>` and runs `std::sqrt` per vertex!), `FT_Outline_Transform`, and `FT_Outline_Decompose` for every character on every call.
  - Cache per `(FontFace, FT_UInt glyphIndex)` (bounded, e.g., 4096 glyphs per face or 16 MiB global cap):
    - `advanceX`, `vertAdvance`, `vertOriginY`, `lastPlainBox` (for `TextExtent` in O(1) without touching FreeType at all!).
    - Pre-decomposed glyph-local contour points/types in 26.6 space (post-`EmboldenLikeGdi` and post-`syntheticItalic`) so `AppendString` translates cached points directly into `GlyphPath` without re-calling FreeType or re-running `EmboldenLikeGdi`.
  - Pre-reserve `GlyphPath::points`/`types` before emitting.
  - **Determinism:** Output points are integer-identical because the cached 26.6 coordinates are literally the exact output of `LoadGlyph` + `FT_Outline_Decompose`.

#### Priority 2 — Parser, Segment Indexer & Subtitle Cache Eviction (`STS.cpp`, `RTS.cpp`, `atlcoll_compat.h`)

- **Confirmed O(N×M) segment creation (`src/subtitles/STS.cpp:2923-2928`):**
  ```cpp
  for(i = 0; i < GetCount(); i++) {
      STSEntry& stse = GetAt(i);
      for(j = 0; j < m_segments.GetCount() && m_segments[j].start < stse.start; j++);
      for(; j < m_segments.GetCount() && m_segments[j].end <= stse.end; j++)
          m_segments[j].subs.Add(i);
  }
  ```
  Replace the inner linear search with `std::lower_bound` on `m_segments` (already sorted by `start`) -> drops 25k-event load from seconds to a few milliseconds. Also `breakpoints.raw().reserve(GetCount() * 2)` and `m_segments.raw().reserve(...)`.
- **Confirmed O(N²) cache sweep + O(N) `CAtlMap::Unlink` (`RTS.cpp:3212-3228`, `atlcoll_compat.h:381-391`):**
  - Give `CAtlMap::Node` a `prev` pointer so `Unlink()` is **O(1)** instead of walking from `m_head`.
  - In `CRenderedTextSubtitle::Render()`, iterate `m_subtitleCache` safely in a single pass (save `next = pos` before removing `key`, never reset `pos = m_subtitleCache.GetStartPosition()`).
- **Confirmed redundant value copies (`RTS.cpp:3111`, `RTS.cpp:3244`):**
  - `STSEntry stse = GetAt(entry);` copies 4 `CString` heap buffers per active subtitle per frame! Change to `const STSEntry& stse = GetAt(entry);`.
- **Confirmed O(L²) string slicing & 50-way tag dispatch (`RTS.cpp:3042-3101`, `RTS.cpp:1715-2805`):**
  - In `GetSubtitle()`, replace `while(!str.IsEmpty()) { ... str = str.Mid(i + 1); }` with an integer cursor `size_t pos` over `const wchar_t*` (`std::wstring_view`) — zero substring allocations while scanning `{...}` blocks and text runs.
  - In `ParseSSATag()`, parse over `std::wstring_view` into a small stack-allocated `SmallVector`/reusable parameter buffer, and dispatch tags by **first character (`switch (cmd[0])`)** + prefix length instead of ~50 sequential `cmd.Find(...)` substring scans + ~50 `cmd == L"..."` comparisons.
- **Confirmed `MOD_GRADIENT` value-copy overhead (`Rasterizer.cpp:1135-1325`, `1428`):**
  - `RasterizerNfo` stores `MOD_GRADIENT mod_grad` by value (`Rasterizer.h:76`), and every `Draw_Grad_*` function makes **another** copy `MOD_GRADIENT mod_grad = rnfo.mod_grad;`! Each `MOD_GRADIENT` contains 4 `MOD_PNGIMAGE` structs, each owning a `CString filename`. Pass `const MOD_GRADIENT*` (or `MOD_GRADIENT*` with row-local state on the stack) — zero `CString` allocations per `Draw()` call.

#### Priority 3 — Outline Widening, Scan-Conversion & Memory Retention (`src/subtitles/Rasterizer.cpp`, `RTS.cpp`)

- **Confirmed heap churn in `CreateWidenedRegion` (`Rasterizer.cpp:575-734`):**
  - Currently loops `y = -ry .. +ry` calling `_OverlapRegion(mWideOutline, mOutline, x, y)`, which allocates a fresh `tSpanBuffer temp` on every iteration (e.g., 241 allocations for `\bord10` at 1080p!).
  - **Fix 3a (Immediate, 100% bit-identical):** Keep a reusable thread-local/member scratch `tSpanBuffer` so `_OverlapRegion` ping-pongs two vectors with zero per-row heap allocations.
  - **Fix 3b (Algorithmic, 100% bit-identical):** Because `mOutline` is sorted by `(y << 32) | x`, group spans by scanline `y` (or maintain a per-row bucketed interval array over `[min_y - ry, max_y + ry]`) and emit exact merged intervals in one pass — reducing `O(ry * |mOutline| * log)` / `O(ry^2 * H)` merging to `O(ry * |mOutline|)` without repeated full-vector copies, or use pairwise binary-tree merging of shifted spans. Verify bit-identical `mWideOutline` output against the original `_OverlapRegion` on every test fixture!
- **Confirmed `ScanConvert` per-word allocations (`Rasterizer.cpp:494-570`):**
  - Reuse a thread-local `ScanScratch` (`mpEdgeBuffer`, `mpScanBuffer`, `std::vector<int> heap`) instead of `malloc`/`free` + `new[]`/`delete[]` on every word.
- **Confirmed memory leaks/bloat in cached `CWord` & `CClipper`:**
  - `Rasterizer::DeleteOutlines()` (`Rasterizer.cpp:719`) is **never called anywhere**.
  - In `CClipper::CClipper` (`RTS.cpp:685-735`), call `DeleteOutlines()` and `_TrashOverlay()` immediately after populating `m_pAlphaMask`. Even better: store `CClipper`'s alpha mask only over its **tight bounding box** `(maskX, maskY, maskW, maskH)` instead of allocating `BYTE[1920 * 1080]` (2.07 MiB) per clipped subtitle! Outside the tight box, the mask value is a constant (`m_inverse ? 0x40 : 0x00`), which cuts peak memory on heavy vector-clipped signs by **10×–50×** and eliminates `memset(2 MiB)` per frame!
  - For non-moving cached `CWord`s (no `\move`/`\mover`/`\moves3`/`\moves4`/`\jitter`/`\banner`/`\scroll` and not `m_fAnimated`), call `DeleteOutlines()` right after `Rasterize()` — freeing `mOutline` and `mWideOutline` (often 20–100 KB per word) while retaining `mpOverlayBuffer`.

#### Priority 4 — Gaussian Blur (`\blur`), Box Blur (`\be`) & Distortion (`\distort`) (`SeparableFilter.h`, `Rasterizer.cpp`, `RTS.cpp`)

- **Gaussian blur (`src/subtitles/SeparableFilter.h:31-128`):**
  1. **Row-major `SeparableFilterY`:** Flip `SeparableFilterY` from `for (x) for (y)` (column-major cache thrashing!) to `for (y) for (x)` with a hoisted interior loop (`y >= half && y < height - half`) that eliminates per-pixel wrap branches (`if (y + yofs < 0)`).
  2. **Eliminate per-pixel hardware integer division:** In both `SeparableFilterX` and `SeparableFilterY`, `accum` is in `[0, 255 * divisor]` (at most ~`2^24`). Precompute an exact 32-bit/64-bit magic multiplier `(uint64_t)accum * magic >> shift` (standard Granlund-Montgomery unsigned division by invariant `divisor`, verified exact for all `0 <= accum <= 255 * divisor`).
  3. **SIMD horizontal & vertical accumulation (SSE2/AVX2/NEON):** Because the interior vertical loop is now row-major and contiguous across `x` (or deinterleaved to a single-channel scratch plane of `mOverlayWidth` bytes instead of stride-2 interlaced bytes!), process 8 or 16 pixels at once in 16-bit/32-bit integer SIMD (`_mm_maddubs_epi16` / `_mm_mullo_epi32` / NEON `vmull_u8`), producing the **exact same `accum`** and exact same quotient as scalar.
  4. **Reuse scratch buffer:** Allocate the blur temp buffer from a thread-local scratch `std::vector<BYTE>` instead of `new BYTE[pitch * mOverlayHeight]` / `delete[]` per word (`Rasterizer.cpp:834`).
  5. **Separate `GaussianKernel` cache:** Avoid recomputing `DetExp` + `new int[width]` when the same `fGaussianBlur` repeats across words.
- **3×3 box blur (`\be`, `Rasterizer.cpp:844-872`):**
  1. **Eliminate per-pass `new[]`/`delete[]`/`memcpy`:** For `\be10`, the current loop runs 10 heap allocations and 10 full-buffer `memcpy`s! Ping-pong a single thread-local scratch buffer.
  2. **Exact 16-bit separable `[1, 2, 1]` decomposition:** Notice `(src[-2-p] + 2*src[-p] + src[+2-p] + 2*(src[-2] + 2*src[0] + src[+2]) + src[-2+p] + 2*src[+p] + src[+2+p]) >> 4` is **algebraically identical** (zero rounding change!) to:
     - Pass H (into `uint16_t` row buffer): `h[i] = src[i-1] + 2*src[i] + src[i+1]` (range `0..1020`, fits in 10 bits!)
     - Pass V: `dst[i] = (h_prev[i] + 2*h_cur[i] + h_next[i]) >> 4`
     This cuts work per pixel from 9 loads + 8 adds to 3+3, operates on 3 rolling row buffers (fits in L1 cache!), and vectorizes cleanly to 8–16 pixels/iteration in SSE2/AVX2/NEON with **bit-exact** output.
- **Distortion & transform (`CWord::Transform`, `RTS.cpp:169-332`):**
  - Hoist `m_style.fontShiftX != 0`, `m_style.fontShiftY != 0`, `is_dist`, and `jitter` out of the `for (size_t i = 0; i < mPathPoints; i++)` loop (specializing the common `!is_dist && !jitter && !shear` case).
  - Note on determinism (`src/compat/det_float.h`): Every operation in `Transform()` uses single-precision IEEE floats with **FMA contraction OFF** and `vsfm::RcpIntel` for `\distort` reciprocal. Any SSE2/NEON 4-wide vectorization of `Transform()` MUST keep FMA off, compute `RcpIntel` scalar once outside the loop (it's already outside the loop for `rxsz`/`rysz`!), preserve exact operation order, and preserve the exact 4-lane reverse `vsfm_rand()` draw order when `jitter` is enabled.

#### Priority 5 — Image Fill (`\1img`–`\4img`) & Gradients (`\1vc`/`\1va`) (`STS.cpp:3881-3959`, `Rasterizer.cpp:1132-1325`)

- **Skip zero-coverage pixels first (proven bit-identical):**
  In `pixmix` (`Rasterizer.cpp:891-900`), when `alpha == 0` (coverage 0) or `color >> 24 == 0`, `a = 0`, `ia = 256`, `a + 1 = 1`; for every 8-bit channel `d` and `c`, `(d * 256 + c) >> 8 == d` with zero carry between the packed `0x00ff00ff` lanes (`255*256 + 255 = 0xFFFF`). Therefore `if (cov == 0) continue;` before `getmixcolor()` and `pixmix()` is **100% bit-identical** and eliminates 50–85% of per-pixel work immediately!
- **Hoist scanline invariants out of `getmixcolor` into dedicated scanline loops inside `Rasterizer.cpp`:**
  - **Mode 2 (`\1img`–`\4img`, `STS.cpp:3905-3954`):**
    - Compute `wy = ((long long)ty + yoffset + clipDiff) % h` **once per row** (not per pixel!), resolving `row1 = pointer[h - 1 - ty]` and `row2 = pointer[h - 2 - ty]` **once per row**!
    - Compute starting `tx = ((long long)0 + xoffset + img.xoffset) % w` once per row, then advance with `if (++tx == w) tx = 0;` instead of a 64-bit modulo `% w` per pixel!
    - Specialize the fast paths outside the pixel loop: `(subpixx == 0 && subpixy == 0)` (no bilinear interpolation needed — straight 1-pixel fetch!) and `bpp == 3` vs `bpp == 4`.
    - Precompute `(img.alpha * (0xff - fadalpha))` or keep exact `div_255_fast` order so every alpha byte matches bit-for-bit.
  - **Mode 1 (4-corner gradient `\1vc`/`\1va`, `STS.cpp:3886-3902`):**
    - Compute `y = (double)ty / (double)height`, `1 - y`, and the left/right vertical-interpolated corner weights **once per row**, then interpolate linearly along `x` (checking exact IEEE double equivalence against `expected.txt`; if `(double)tx + xoffset` rounding matters at 1-ULP boundaries, keep `invW = 1.0 / width` or exact division only on non-zero coverage pixels, which already skips >50% of pixels).
    - Also hoist `(0xff - fadalpha)` multiplication and eliminate cross-TU call overhead.

#### Priority 6 — Alpha Compositing, SIMD & Frame Buffer Reuse (`Rasterizer.cpp`, `csriapi.cpp`, `mem_subpic.cpp`, `bdnxml_writer.cpp`)

- **SIMD `pixmix` & `pixmix2` (`Rasterizer.cpp:891-1130`):**
  - The scalar formula in `Rasterizer.cpp:893-900` is pure 16-bit integer math (`(dst_ch * (256 - a) + src_ch * (a + 1)) >> 8`, `dst_a = (dst_a * (256 - a)) >> 8`), derived directly from upstream's SSE2 kernel (`Rasterizer.cpp:880-889`).
  - Implement **bit-exact** SSE2 (4 pixels/iter), AVX2 (8 pixels/iter, runtime-dispatched via `CCpuID`), and ARM NEON (4 pixels/iter) variants for the hot `Draw_noAlpha_spFF_Body`, `Draw_noAlpha_spFF_noBody`, `Draw_noAlpha_sp_Body`, `Draw_noAlpha_sp_noBody`, and `Draw_Alpha_*` paths:
    - First check a 4-pixel (or 8-pixel) coverage chunk for all-zero (`movemask == 0` -> skip whole vector!).
    - In `Draw_Alpha_*`, hoist `MOD_MOVEVC` row bounds (`!enable` case) out of the inner pixel loop so the inner loop reads a contiguous `const BYTE* amRow` pointer instead of calling `GetAlphaValue(wt, h)` with 6 branches per pixel!
- **CSRI `LaySurfaceOverBgra` bbox restriction (`src/vsfilter/csriapi.cpp:181-212, 272-275`):**
  - `rts->Render(...)` already writes `rendered_bbox`, yet `LaySurfaceOverBgra` currently iterates `y = 0..h`, `x = 0..w` across the entire 1920×1080 surface! Clamp `rendered_bbox` to `[0, w) x [0, h)` and iterate ONLY over `rendered_bbox`, cutting CSRI BGRA compositing & clear cost by 10×–50× on typical frames.
- **`MemSubPic` SIMD (`src/subpic/mem_subpic.cpp`):**
  - Vectorize `MemSubPic::Lock()` dirty-rect clear (`0xFF000000`), `Unlock()` ARGB→AxYU/AxYV conversion, and `AlphaBlt` RGB32/YV12/NV12/P010 loops with SSE2/NEON (matching exact scalar integer arithmetic).
- **`bdnxml_writer` dirty-rect clear (`src/bdnxml/bdnxml_writer.cpp:447`):**
  - Track `prevBbox` and clear only `prevBbox` instead of `surface.Clear()` (`std::fill` over 8 MiB per frame at 1080p).

#### Priority 7 — Parallel Rendering Opportunities (Deterministic)

Two safe, deterministic parallelism models are worth measuring once single-threaded hotspots (Priorities 1–6) are fixed:
1. **Event-level parallel rasterization in `CRenderedTextSubtitle::Render()` (`RTS.cpp:3239-3715`):**
   - When a frame has `>= 4` active events (heavy sign/karaoke frames often have 20–200 simultaneous events), split `Render()` into two phases:
     - **Phase A (parallel):** Prepare/parse/layout/`ScanConvert`/`CreateWidenedRegion`/`Rasterize` each `CSubtitle` on a small persistent thread pool (using per-thread `FT_Library` handles or per-worker font-face clones to avoid `Library::Get().lock` contention, and thread-local `ScanScratch`/blur buffers).
     - **Phase B (sequential in layer+readorder):** Composite the pre-rasterized words onto `SubPicDesc` in exact `LSubLess` order.
   - **Determinism caveat:** `vsfm_srand`/`vsfm_rand` is already `thread_local` (`src/compat/text_compat.cpp`), and Phase B preserves exact painter's order, so output is **100% bit-identical** regardless of thread scheduling! (Careful: `CScreenLayoutAllocator::AllocRect` is order-dependent for colliding non-`\pos` dialogue lines, so `AllocRect` runs sequentially in Phase B or only for non-`\pos` lines; heavy signs almost always carry `\pos`/`\move`.)
2. **Row-band parallel blur (`SeparableFilterX`/`Y`)** for very large single overlays (e.g. > 256K pixels) using the same thread pool (never OpenMP, which adds `libgomp`/`vcomp` dynamic dependencies forbidden by `ci.yml:223`).

### 3.4 Golden-Image Pixel-Exactness Test Gates

Every optimization commit in #2528 must pass **zero-tolerance pixel-exactness** gates on Linux and Windows:
1. **`render-consistency` (`tests/consistency/run.py`):** 368 events across 9 scripts (`drawing`, `names`, `text`, `w2-clip`, `w2-img-attached`, `w2-karaoke`, `w2-matrix-tv709`, `w2-positions`, `w2-styles`), SHA-256 of decoded RGBA pixels must match `tests/consistency/expected.txt` bit-for-bit on Linux x64/aarch64, macOS arm64/x64, and Windows x64/x86/arm64.
2. **`csri-cases` (`tests/csri/run_cases.py`):** All `\1img`, `[Graphics]`, `CSRI_F_BGRA`, `CSRI_F_BGR_`, and `vsfm_render_native` checks.
3. **`vapoursynth` & `vobsub` (`tests/vsplugin/run.py`, `tests/vobsub/run.py`):** Multi-format (YUV420P8/10/16, YUV422P, Gray, RGB24/48) SHA-256 manifest match against `tests/vsplugin/expected.txt`.
4. **Unit & regression suites:** `det-float`, `num-compat`, `regression-{clip-bottom-edge,empty-header-values,huge-stretch,img-huge-offset}`, plus the CI ASan/UBSan/LSan + `fuzz_render` job (ensuring caches/scratch pools introduce zero leaks or UAFs).
5. **New benchmark golden manifest (`tests/bench/expected_sha256.txt`):** Record frame pixel SHA-256 digests from unoptimized `v1.4.0-hikari.1` (`017279b3`) across all 6 heavy benchmark scripts (`01_heavy_karaoke` through `06_csri_bgra_live`) **before** any optimization lands; `run_bench.py` fails immediately if any optimization changes a single pixel.

---

## 4. Clean Wave 2 Execution Split (#2348 vs #2528)

To execute #2348 (DirectShow filter) and #2528 (speed & memory pass) concurrently in `altqx/VSFilterMod` without fighting over core headers:

### 4.1 Freeze the Seam First (PR 0 or Pack P8a Day 0)
Land or agree on the exact `src/dshow/vsfm_dshow_core.h` contract (Section 2.2) first. Neither track needs to change this header during implementation.

### 4.2 Disjoint File Ownership Matrix

| Area / Files in `altqx/VSFilterMod` | Wave 2 Track A (#2348 DirectShow) | Wave 2 Track B (#2528 Speed & Memory) |
| --- | --- | --- |
| `src/dshow/**` (`vsfm_dshow_core.{h,cpp}`, `BaseClasses/`, `dsutil/`, `subpic/`, `DirectVobSub*`, `SubtitleInputPin*`, `MinimalPPage*`, `VSFilter.cpp`, `.def`, `.rc`) | **Owns** | Untouched |
| `src/subtitles/VobSubFile.{h,cpp}` (`CVobSubStream` addition) | **Owns** | Untouched |
| `tests/dshow/**` | **Owns** | Untouched |
| `src/font/**` (`font_engine.{h,cpp}`, `font_provider_*.cpp`) | Read-only (`AddMemoryFont`) | **Owns** |
| `src/subtitles/{STS,RTS,Rasterizer,SeparableFilter}.{h,cpp}` | Read-only (called via `vsfm_dshow_core.cpp`) | **Owns** |
| `src/compat/atlcoll_compat.h`, `cstring_compat.h` | Untouched | **Owns** |
| `src/subpic/mem_subpic.{h,cpp}` | Untouched (DirectShow has its own `src/dshow/subpic/MemSubPic.{h,cpp}` or calls core) | **Owns** |
| `src/vsfilter/csriapi.cpp`, `src/bdnxml/bdnxml_writer.cpp` | Untouched | **Owns** |
| `tests/bench/**` | Untouched | **Owns** |
| `meson_options.txt`, `meson.build`, `.github/workflows/ci.yml` | Adds `directshow` option, `vsfm_core_lib`/`vsfm_dshow`/`vsfm_baseclasses` split, Windows MSVC DirectShow CI & `dshow-parity` test | Minimal: adds `tests/bench` optional target / new perf `.cpp` files if any (rebase cleanly after Track A's `meson.build` split) |

### 4.3 Recommended Merge & Release Sequence
1. **Track B (#2528) Step 1 (Baseline capture):** Run `run_bench.py` against `cgyihai v1.4.0`, `v1.4.0-hikari.1`, `Masaiki r5.3.1`, and `cgyihai v1.50.0` on Linux x64 and Windows x64 (Winix) and freeze `tests/bench/expected_sha256.txt`.
2. **Track A (#2348) & Track B (#2528) run in parallel** on separate branches of `altqx/VSFilterMod` with disjoint file ownership.
3. **Merge order into `altqx/VSFilterMod` `main`:**
   - Merge Track B (#2528) first (or Track A first — the only shared touchpoint is `meson.build`, where `vsfm_src` lists core files and `vsfm_dshow_core.cpp` only calls stable public methods on `CRenderedTextSubtitle`, `CVobSubFile`, `CVobSubStream`, and `FontEngine::Get().AddMemoryFont`).
   - Run the combined CI matrix (Linux x64/aarch64, macOS universal, Windows x64/x86/arm64 MSVC + `dshow-parity` + sanitizers + fuzz + cross-platform consistency).
   - Run final Winix validation: `regsvr32` + MPC-BE / MPC-HC live playback + final Windows x64 benchmark comparison table.
4. **Cut fork release `v1.4.0-hikari.2` (or `v1.4.1-hikari.1`):** Publishes unified Windows `vsfiltermod.dll` (CSRI + AviSynth+ + VapourSynth + DirectShow) and Linux/macOS archives, then bump the pinned VSFilterMod release URL/SHA256 in `altqx/hikari` packaging/CI.
