# Styles, Glyph Coverage & Collection Checklist

## Precedence & Identity Rules

1. Subtitle file attachments (`[Fonts]` in `.ass` / `font-file:` in `.hss`)
2. Project `fonts = [...]` folders in `.hikari/project.toml` (loaded as memory fonts)
3. User Settings Fonts folder
4. Platform font provider (DirectWrite on Windows, Fontconfig on Linux, CoreText on macOS)

Note: libass picks the face with the highest style-match score. An installed real Bold face can beat a Regular-only face from an earlier source if the style requests Bold (`-1` or `weight: 700`). Attach the matching Bold/Italic faces explicitly to avoid synthetic emboldening or cross-source surprises.

## Common Typography Defects to Flag

- **Unscaled borders (`ScaledBorderAndShadow: no`):** Outlines and shadows look twice as thick on 720p vs 1080p playback; prefer `yes` (`.hss` default `scaled-border: yes`).
- **Missing Bold/Italic weight files:** A family with only Regular installed causes faux bold/oblique that differs across OS renderers.
- **TTC/OTC collection collisions:** Never assume one `.ttc` equals one face; verify the exact face index and family name.
- **CJK / vertical text:** In `.hss`, set `vertical` on `[style]` (compiles to `@Fontname` in ASS) and `direction: ltr|rtl` when mixing bidi text.
- **Subsetting caveats:** Subsetting in MKV mux renames font name IDs 1/4/6 with a hash prefix inside the muxed ASS only, leaving `.hss`/`.ass` and font files untouched. Symbol fonts or complex shaping tables that render differently after subsetting are attached whole automatically.

## Quick Style Reference (`.hss` vs ASS)

```hss
[style Default]
font: 72 Gandhi Sans
colours: &H00FFFFFF &H000000FF &H00201010 &H80000000
border: 1 3 1.5
align: 2
margins: 120 120 54
```
