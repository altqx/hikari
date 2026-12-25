# HikariSub Fonts & ASS Styles Reference Specification

## ASS `[V4+ Styles]` & `.hss` `[style Name]` Fields

Every ASS style carries 23 fields; `.hss` groups related fields and omits defaults:

| ASS Field | `.hss` Field | Meaning & Default |
|---|---|---|
| `Name` | `[style Name]` | Case-sensitive unique style name (no `]` in `.hss`; `,` becomes `;` in ASS) |
| `Fontname`, `Fontsize` | `font: <size> <family>` | Font family name and size in script pixels (always written) |
| `PrimaryColour`, `SecondaryColour`, `OutlineColour`, `BackColour` | `colours: <c1> <c2> <c3> <c4>` | `&HAABBGGRR` (`00` opaque, `FF` transparent); defaults white / red / black / black |
| `Bold`, `Italic`, `Underline`, `StrikeOut` | `face:` / `weight:` | ASS flags `-1` (on) / `0` (off), or numeric CSS weight (`100`–`900`) for Bold |
| `ScaleX`, `ScaleY` | `scale: <x> <y>` | Horizontal/vertical percent (`100 100`) |
| `Spacing`, `Angle` | `spacing:`, `angle:` | Extra letter spacing in px (`0`), Z rotation in degrees (`0`) |
| `BorderStyle`, `Outline`, `Shadow` | `border: <bs> <o> <s>` | `1` = outline + drop shadow, `3` = opaque box; default `1 2 2` |
| `Alignment` | `align:` | Numpad alignment `1`–`9` (`2` bottom-center, `5` center, `7` top-left, `8` top-center) |
| `MarginL`, `MarginR`, `MarginV` | `margins: <l> <r> <v>` | Margins in script pixels (`10 10 10`) |
| `Encoding` | `encoding:` | Legacy charset integer (`1` default, `128` Shift-JIS, `0` ANSI) |
| *(HSS only)* | `direction:`, `vertical`, `srv3:` | Base bidi direction (`auto`\|`ltr`\|`rtl`, compiles to LRM/RLM), vertical (`@Font`), YouTube srv3 options |

### Script Resolution & Scaling

- `PlayResX` / `PlayResY` define the coordinate space for `\pos`, `\move`, `\org`, `\clip`, font size, and margins.
- `LayoutResX` / `LayoutResY` (when present) decouple aspect/layout scaling from `PlayRes`.
- `ScaledBorderAndShadow: yes` (default in `.hss`) scales `\bord`, `\shad`, and margins with script resolution rather than video pixels.

## Renderer-Verified Font Identity & Precedence (ADR 0007)

HikariSub verifies font identities against the actual **libass** renderer (and DirectWrite/fontconfig provider), never trusting GUI family-name matching alone.

- **Font precedence order:**
  1. Subtitle file's own attachments (`[Fonts]` in `.ass` / `font-file:` in `.hss`)
  2. Project `fonts = [...]` folders in `.hikari/project.toml` (loaded as memory fonts)
  3. User Settings Fonts folder
  4. Platform system fonts (DirectWrite on Windows, Fontconfig on Linux, CoreText on macOS)
  - libass picks the best style match score; ties go to the earlier source, while an exact bold/italic match in a later source beats a synthetic bold/italic in an earlier source.
- **Identity facts preserved:** source bytes/SHA-256, TTC/OTC collection face index (never collapsed), variable font named-instance coordinates, synthetic bold/italic simulation flag, and fallback provenance.
- **Authored names stay intact:** Localized/typographic/PostScript names are searchable metadata; HikariSub never silently rewrites authored style or `\fn` names.

## Glyph Coverage, Fallback & Collection

- **Full-document scan:** Inspects every used style plus every inline `\fn`, `\r`, `\b`, and `\i` override across Dialogue text (skipping vector drawings `\p1`..`\p0`, which require no glyphs).
- **Distinct statuses:**
  - **Captured / Verified:** exact requested face bytes found and verified by re-rendering in an isolated font environment.
  - **Missing font:** requested family not found anywhere.
  - **Missing glyph / Fallback:** libass substituted another font for one or more characters (common with CJK, emoji, rare punctuation, RTL, combining marks). Because portable replay cannot reconstruct host fallback resolvers, fallback-dependent scripts are **never** marked complete — fix by switching to a font with full glyph coverage or tagging those characters with an explicit `\fn` font that is attached.
- **Licensing (`fsType`):**
  - Restricted License fonts warn and require explicit user opt-in before attaching.
  - `fsType` bit 8 (No Subsetting) prevents subsetting; the font is attached whole.
- **Subsetting in MKV mux:** Off by default. When enabled, retains all used characters plus shaping/vertical/ligature forms, renames name IDs 1/4/6 with a hash prefix (≤ 31 chars) **only inside the muxed ASS**, and falls back to attaching whole if rendering differs.
- **Attachment MIME types:** RFC 9559 (`font/ttf`, `font/otf`, `font/collection`, `font/sfnt`) by default; `legacy-font-types` switches to `application/x-truetype-font` / `application/vnd.ms-opentype` for older players.

## Live Inspection

Read `hikari://fonts/active` for the active document's referenced font families, style usage, inline `\fn` overrides, and `.hss` `font-file:` entries, alongside `hikari://documents/{id}/styles` and `hikari://documents/{id}/info`.
