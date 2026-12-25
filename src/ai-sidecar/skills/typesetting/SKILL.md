---
name: typesetting
description: Typesetting signs in ASS and .hss subtitles, including 4-point perspective pinning, motion tracking, font matching, colour sampling, clipping, vector drawings, and visual QA against video frames. Use it to place, size, rotate, track, colour or clip text over onscreen signs and titles.
---

# Typesetting

A typeset sign sits over onscreen text in the sign's exact perspective, motion, font, size, and colours so the translation reads as part of the picture. See [override tags reference](references/tags.md), [motion & perspective pinning](references/motion-and-perspective.md), and `hikari://spec/motion-and-perspective`.

## Steps

1. **Inspect media, fonts, and the sign frame.**
   - Read `hikari://media/active` (resolution, FPS, active renderer `libass` vs `vsfiltermod`), `hikari://documents/{id}/info` (`PlayResX`/`PlayResY`), and `hikari://fonts/active`.
   - Activate `typeset` via `search_tools`. Call `video_keyframes` to lock shot boundaries, then inspect the clean frame with `video_frame` (`line`, `subtitles: false`, `full: true`).
2. **Match font and sample colours accurately.**
   - Match weight, serif/sans character, and proportions from `hikari://fonts/active` / `styles_list`.
   - Sample exact sign fill, outline, and background colours with `video_colours` (never eyeball hex values).
3. **Solve geometry deterministically.** Write font, size, colour, and border tags first so text measurement matches final glyphs, then let solvers emit exact tags:
   - `typeset_perspective`: 4-point perspective pinning (`[TL, TR, BR, BL]` in script coordinates) -> `\pos`, `\org`, `\frx`, `\fry`, `\frz`, `\fax`, `\fscx`, `\fscy`.
   - `typeset_clip`: rectangle or vector `\clip`/`\iclip` (for occlusions or sign masks).
   - `typeset_drawing`: `\p1` vector shape for background patches or shapes.
   - `typeset_shift`: shifts `\pos`, `\move`, `\org`, and `\clip` together across moving frames.
   - `typeset_hydra`: sets/adds/multiplies/gradients one tag (`\blur`, `\bord`, `\1c`, `\fax`, ...) across Lines.
4. **Track moving or panning signs.** Use `\move` for linear camera pans inside one shot, frame-by-frame `[motion]` blocks (After Effects 6.0 keyframe data) in `.hss`, or Power-Pin quads for perspective-changing signs.
5. **Visual QA before and after apply.**
   - Run `typeset_check` to verify rendered ink lands on the sign's corners/box in script coordinates.
   - Commit all Lines of the sign atomically with `typeset_apply` (use `document_apply` only for non-positioned Lines).
   - Inspect the final composited frame with `video_frame` (`subtitles: true`) to catch clipping, blur halo, or occlusion defects.

## Rules

- Keep the Line's Style unless asked; put sign-specific differences in the first override block.
- Scale video pixel `(vx, vy)` to script `(vx * PlayResX / videoWidth, vy * PlayResY / videoHeight)`.
- Use `\an5` when centering on a point and `\an7` for top-left alignment; set `\bord0\shad0` unless the sign actually has a border or shadow.
- Never hand-compute `\frx`, `\fry`, `\frz`, `\fax`, or `\org` — always call `typeset_perspective`.
- Avoid VSFilterMod-only tags (`\1img`–`\4img`, `\jitter`, `\distort`) unless `hikari://media/active` shows `vsfiltermod` and the target player supports it; use `node-editor` (`textures.image`) for portable libass image traces.
- Name each edit clearly, such as `"Typeset shop sign at 04:12"`.
