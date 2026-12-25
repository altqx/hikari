---
name: fonts-and-typography
description: Auditing fonts, missing glyphs, fallback, font collection, subsetting, and ASS style design in HikariSub. Use it to inspect active fonts, pair or tune ASS styles, diagnose font mismatches or fallback issues, and prepare fonts for MKV muxing.
---

# Fonts & Typography

HikariSub verifies fonts against the actual **libass** renderer (ADR 0007), never assuming GUI family matches equal rendered glyphs. Read `hikari://spec/fonts-and-styles` for the full field table and [styles and collection reference](references/styles-and-collection.md) for audit checklists.

## Steps

1. **Inspect active fonts and styles.** Read `hikari://fonts/active` (referenced families, styles, inline `\fn` counts, `.hss` `font-file:` entries) and `hikari://documents/{id}/styles` + `hikari://documents/{id}/info` (`PlayResX`/`PlayResY`, `ScaledBorderAndShadow`).
2. **Audit style consistency & hierarchy.**
   - Check that dialogue, signs, songs, and italics use intentional font sizes relative to `PlayResY` (e.g. at 1080p, main dialogue is typically 62–76 px with 2–3 px outline and subtle shadow or blur).
   - Verify `Alignment` (numpad 1–9), `BorderStyle` (`1` outline+shadow vs `3` opaque box), and margins so lines stay inside title-safe bounds without colliding with signs.
3. **Catch missing glyphs & silent fallback.**
   - Watch for characters outside a Latin font's coverage (CJK kanji/kana, curly quotes, em-dashes, musical notes `♪`, RTL, combining marks, emoji).
   - Never treat host-assisted fallback as portable: switch to a font that covers the glyphs or wrap those characters with an explicit `\fn` to an attached font.
   - Ignore vector drawings (`\p1`..`\p0`) — they do not require font glyphs.
4. **Prepare for collection & MKV muxing.**
   - Remember precedence: subtitle attachments > Project `fonts = [...]` folder > Settings Fonts folder > OS fonts.
   - Check `fsType` warnings (Restricted License requires explicit user opt-in; No-Subsetting bit 8 attaches whole).
   - Prefer RFC 9559 MIME types (`font/ttf`, `font/otf`, `font/collection`) unless targeting legacy players (`legacy-font-types`).

## Rules

- Never silently rewrite authored font names or style names unless the user asks.
- Remember ASS colours are `&HAABBGGRR` (`00` opaque, `FF` transparent), not RGB.
- When editing styles through `document_apply`, keep untouched style fields intact and name the edit clearly.
- Verify visual typography changes on a real frame with `video_frame` (`subtitles: true`).
