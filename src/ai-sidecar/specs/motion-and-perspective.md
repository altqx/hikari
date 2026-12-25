# HikariSub Motion Data & 4-Point Perspective Pinning Specification

HikariSub implements native After Effects 6.0 motion-data tracking (`hikari-motion-data`) and 4-point perspective pinning (`hikari-visual-tools`), exposed through `.hss` `[motion]` blocks, visual tools, and the `typeset_*` HA1 solvers.

## Motion Data (`hikari-motion-data`)

### After Effects 6.0 Keyframe Data Format

`hikari-motion-data` parses and writes standard Mocha / After Effects 6.0 Keyframe Data:

```text
Adobe After Effects 6.0 Keyframe Data

	Units Per Second	23.976
	Source Width	1920
	Source Height	1080
	Source Pixel Aspect Ratio	1
	Comp Pixel Aspect Ratio	1

Position
	Frame	X pixels	Y pixels	Z pixels
	0	812.50	640.25	0
	1	813.75	640.50	0

Scale
	Frame	X percent	Y percent	Z percent
	0	100.00	100.00	0
	1	100.20	100.20	0

Rotation
	Frame	Degrees
	0	0.00
	1	-0.10

End of Keyframe Data
```

- `Source Width` and `Source Height` must be positive (`< 2^31`).
- `Position`, `Scale`, and `Rotation` must contain the same non-zero frame count.
- **Rotation sign:** After Effects degrees are clockwise, the **opposite** sign of ASS `\frz` (counter-clockwise). HikariSub converts automatically.

### `.hss` `[motion id]` Block

In `.hss`, motion tracking is non-destructive and generated at compile time:

```hss
[motion m2k7d4qa]
source: p7d4n2ce
fps: 23.976
size: 1920 1080
frames: 1520 1598
reference: 1
frame-times: video
playres: 1920 1080
follow: x y scale rotation rect-clips vector-clips
generator: 1
track:
  812.5 640.25 100 100 0
  813.75 640.5 100.2 100.2 -0.1
```

- `follow:` subset of `x`, `y`, `scale`, `rotation`, `rect-clips`, `vector-clips`, `rect-to-vector` (default: `x y scale rect-clips vector-clips`).
- Flags: `absolute`, `origin`, `clips-only`, `linear`, `keep-transforms`.
- `scale-tags:` subset of `border`, `shadow`, `blur` (default: all three), plus `blur-scale:` (default `1`).
- `clip-track:` / `clip-follow:` allow tracking clips on a separate track from text.
- Any source Line extending outside `frames:` fails validation in Problems and produces no output.
- In `.ass`, imported Aegisub-Motion sets keep `motion-set:` UUID and `motion-original:` text for clean revert.

### Extending & Extrapolating Tracks

- **Extend tracked lines (`extend_tracked_lines`):** Fits per-channel polynomials of degree 1–3 chosen by k-fold cross-validation, halving the window toward the extended edge while residual error ≥ `0.003`, then generates N additional frames.
- **Extrapolate `\move` (`extrapolate_move`):** Projects a timed `\move(x1,y1,x2,y2,t1,t2)` linearly across the Line's full span.

## 4-Point Perspective Pinning

The Perspective visual tool (`VIDEO_TOOL_PERSPECTIVE`, key `Q`) and the deterministic `typeset_perspective` HA1 solver map a flat ASS Line onto an arbitrary 3D-tilted plane defined by 4 corners:

- **Quad order:** `[topLeft, topRight, bottomRight, bottomLeft]` in **script coordinates** (`PlayResX × PlayResY`).
- **Coordinate conversion:**
  - Frame image pixel `(ix, iy)` -> video pixel `(crop.x + ix * crop.width / width, crop.y + iy * crop.height / height)`
  - Video pixel `(vx, vy)` -> script pixel `(vx * PlayResX / videoWidth, vy * PlayResY / videoHeight)`
- **Tags produced:** `\pos`, `\org`, `\frx`, `\fry`, `\frz`, `\fax`, `\fscx`, `\fscy`. Do NOT hand-compute 3D rotations or `\fax` — always call `typeset_perspective` after writing font/size/colour/border tags so text measurement matches the final glyphs.
- **Outer ambient plane:** Stored in `.hss` as `plane:` (and in `.ass` extradata as `_aegi_perspective_ambient_plane`) so re-opening the tool preserves the full reference quad.
- **Power-Pin tracks:** `derivePowerPinTrack` / `parsePowerPin` export and re-import per-frame 4-corner perspective quads (arch.DerivePerspTrack layout) for moving/zooming tilted signs.

## End-to-End AI Tracking & Typesetting Workflow

1. Inspect `hikari://media/active` and `hikari://documents/{id}/info` (`PlayResX`/`PlayResY`), then activate the `typeset` group via `search_tools`.
2. Call `video_keyframes` to verify exact shot boundaries (a sign stays within one shot).
3. Inspect the sign on clean frames via `video_frame` (`subtitles: false`, `full: true`), sample fill/border/background colours with `video_colours`.
4. Compute exact tags with `typeset_perspective`, `typeset_clip`, `typeset_drawing`, `typeset_shift`, and `typeset_hydra`.
5. Validate ink placement with `typeset_check` (rendered alone on the target frame vs expected quad/box).
6. Commit atomically with `typeset_apply`, then visually confirm the composited frame with `video_frame` (`subtitles: true`).
