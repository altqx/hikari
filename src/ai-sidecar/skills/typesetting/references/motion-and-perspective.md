# Motion Tracking & 4-Point Perspective Pinning

## Coordinate Mapping Pipeline

1. **Image pixel `(ix, iy)` -> Video pixel `(vx, vy)`:**
   `vx = crop.x + ix * crop.width / width`
   `vy = crop.y + iy * crop.height / height`
2. **Video pixel `(vx, vy)` -> Script coordinate `(sx, sy)`:**
   `sx = vx * PlayResX / videoWidth`
   `sy = vy * PlayResY / videoHeight`

`video_colours` takes **video pixels**; `typeset_perspective`, `typeset_clip`, `typeset_check`, `\pos`, `\move`, `\org`, and `\clip` take **script coordinates**.

## 4-Point Perspective Pinning Checklist

1. Author font (`\fn`), size (`\fs`), bold/italic, spacing, `\bord`, `\shad`, and colours BEFORE calling `typeset_perspective` — the solver measures rendered glyph extents.
2. Supply corners in clockwise order: `[topLeft, topRight, bottomRight, bottomLeft]`.
3. Verify with `typeset_check` against the same corners/box. If ink drifts > 1–2 px, adjust corner coordinates or font aspect and re-solve.
4. For angled signs with foreground occlusions (a character walking in front), add a `typeset_clip` (`\iclip`) on the exact frames where the foreground crosses the sign.

## Motion Tracking in `.hss` vs `.ass`

- **Linear pan/zoom (constant velocity):** One Line with `\move(x1,y1,x2,y2,t1,t2)` (or `\t(\fscx...\fscy...)`). Always check `video_keyframes` so start/end align cleanly to shot cuts.
- **Non-linear camera shake / rotation / tracking:** Use `.hss` `[motion id]` (non-destructive, compiles frame-by-frame from After Effects 6.0 keyframe data with `follow: x y scale rotation rect-clips vector-clips`). Remember AE rotation is opposite sign to ASS `\frz`.
- **Extending tracks:** Use `extend_tracked_lines` (polynomial fit, degree 1–3) when a track stops a few frames short of a scene cut.
- **Visual QA:** Always check start frame, middle frame, and last frame of a tracked sign with `video_frame` (`subtitles: true`) to ensure zero 1-frame flash at cuts or drift across the shot.
