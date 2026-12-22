# Icons

HikariSub's UI icons are drawn in house by `tools/icons/draw_icons.py` into `src/ui/icons` (SVGs and `manifest.json`). This page holds the drawing rules; [docs/ux/icons.md](docs/ux/icons.md) covers where icons go, colour states, accessibility and the history of each round.

## Origin

The Quiet redraw ([#1578](https://github.com/altqx/hikari/issues/1578), 2026-12-01). The owner asked for every icon to be redrawn to fit Quiet ([ADR 0033](docs/adr/0033-quiet-visual-language.md)), and left the style to the product. Each trait comes from the Quiet UI ([visual-language.md](docs/ux/visual-language.md)):

- **Weight.** The 13-unit body text's regular stems are 1.1 px (Noto Sans and Liberation Sans, measured), so lines are 1 unit. The 1.25 and 1.5 candidates looked heavier than the menu labels beside them and lost pixel alignment at 100 %.
- **Corners.** Quiet rounds controls 4 on 24 (a sixth of their height), so frames round 2 on their 13-unit keyshapes.
- **Shapes.** The platform's humanist sans, so caps and joins are round and curves are true arcs.
- **Tones.** Quiet is one flat surface with one accent, so icons are one tone with an accent layer.
- **Detail.** Menus are 24 high and the tool rail 28, so an icon carries 2–4 parts.

## Rules

Values are in viewBox units; one unit is one pixel at 16 px.

| Trait | Value |
| --- | --- |
| Canvas | `0 0 16 16`; every coordinate, length and radius on the 0.25 grid |
| View | Straight on |
| Construction | Stroked paths. Solid shapes only where mass is the symbol (play, pause, stop, the next and previous triangles, bold B, handles, swatches); a solid shape is filled and stroked so it keeps the round join |
| Live area | Stroke centres from 1.5 to 14.5. Badges, corner handles, an action's arrow and pixel letters may reach the box's edge |
| Weight | 1, uniform. Straight strokes on half-unit coordinates |
| Caps and joins | Round, set once on the root |
| Frame corners | 2 on frames whose shorter side is 6 or more; 1.5 when it is 4 to 6; 1 below 4; 0.5 on small filled marks. Corners stay sharp where the corner is the meaning: a page's folded corner, selection and crop handles, chamfers, diamonds, the boolean shape icons and hatched gradient frames |
| Fills inside frames | A fill that reaches a rounded frame's corner takes the frame's inner radius (the frame's minus 0.5) on that corner only |
| Optical size | A lone circle has radius 6.5; a lone square is 13 × 11 or smaller |
| Minimum gap | 1 at 16 px |
| Tones | `currentColor` only, plus one accent layer `<g id="accent">` that the image provider tints in the theme's accent: the modifier, the direction of a move, the part a tool acts on, a colour swatch. The icon must read in one colour |
| Modifiers | Badges in the lower-right box 9–15, centre (12, 12), the base cut back to leave a 1-unit gap. Plus, clock, cross, reload and up arrow, each the same for its family |
| Arrowheads | A notched solid head: 2.75 deep and 5 wide with a 1-unit notch at its back, or 1.75 deep, 2.5 wide, 0.75 notch in a badge and on a shaft shorter than 6 per head. On a line it ends at the line's end; on an arc its back sits on the arc's end and it points along the tangent. A head keeps 1.5 from the rest of the icon (1 for a badge head), or no less than the drawn chevron did; the regular head that doesn't fit takes the badge size, and an icon where a head fits neither keeps its chevrons. Plain solid triangles are play and playhead marks only. `OPEN_HEAD_ROLES` keep their drawn open chevrons (owner) |
| Signature | Circular arrows open at the top; a keyframe is a diamond; a note's head is a tilted oval |

## Pipeline

`draw_icons.py` writes every icon through `quiet_corners`, which reads the stroked paths and `rect`s and applies the frame-corner and fill rules above, then `arrowheads`, which turns each chevron drawn at a line's end into the head above. So the per-icon geometry keeps the plain corners and chevrons it was drawn with. `SHARP_ROLES` lists the icons it leaves alone. Both passes take the size's `Grid` (`GRID_16`, `GRID_32`), which holds the radii, heads and clearances below. The script is the pipeline; nothing else builds the icons.

## Sizes

- **16 px** in menus, tool strips, panel headers, the tool rail, tabs and the status bar: the drawings above.
- **32 px** in message boxes, empty states, the Home page's Recent rows, What's New, the update and crash windows, the Plugins panel and a few large buttons. A role with `size32` in the manifest has its own drawing in `assets/icons/32/` ([#1579](https://github.com/altqx/hikari/issues/1579)), the same picture with the detail a 32-unit canvas allows, to the rules below. The others draw the 16 px vectors at the device's pixels.
- Gaps are checked at each drawing's own size, 100 %.

| Trait (32 px) | Value |
| --- | --- |
| Canvas | `0 0 32 32`, quarter grid |
| Weight | 1.5. Straight strokes on .25 or .75, so both edges land on pixels at 200 % |
| Live area | Stroke centres from 2.75 to 29.25 |
| Optical size | A lone circle has radius 13.25; a lone square is 26.5 × 22.5 or smaller |
| Frame corners | 4 on frames whose shorter side is 12 or more; 3 when it is 8 to 12; 2 below 8; 1 on small filled marks; 2 or 3 on the warning triangle and the error octagon |
| Minimum gap | 1.5 |
| Modifiers | Lower-right box 18–30, centre (24, 24); the base's stroke edges stop 1.5 outside it |
| Arrowheads | 4.5 deep, 8 wide, 1.5 notch; 3 deep, 4.5 wide, 1 notch in a badge, on an arm of 3.6 or less or on a shaft shorter than 12 per head. Clearance 3 (2 for the small head) |

Weight 1.5 because, next to the empty state's 13-unit title at 2×, it sat closest to the text's stems in the muted colour. 2 closed the 32-unit gaps, and 1.25 faded.

## Decisions

- **Line weight 1, not 1.25 or 1.5.** All three were drawn and compared in a menu, the tool rail and a panel header in four themes (`evidence/w9-ds-1578`). 1 matched the labels and stayed crisp at 100 %.
- **One notched head, two sizes** (owner, Q962). Before #1578 the set had 18 head sizes: chevrons with arms from 1.4 to 6.4 on straight arrows and solid triangles on circular ones. Plain solid heads, larger open chevrons and the notched head were compared on all 130 arrows (`evidence/w9-ds-1578`, `arrowheads/`); open chevrons read as hooks on the circular arrows, and the notch keeps the head apart from the play triangle.
- **No filled selected state.** The product shows selection on the button, never by filling the icon, so bodies aren't drawn as one fillable outline.
- **Corners come from the pipeline, not from each icon.** One pass keeps the radius the same on every icon and makes a radius change one constant.
- **`rect` with `rx="1"` means "a frame".** The pass rounds those to the frame rule; other radii are kept as drawn.
- **No brand marks.** GitHub, GitLab and Forgejo show their own logos where a host is named; a redrawn logo reads as fake.
- **32 px weight 1.5, not 2.** The 16 px drawings scaled up are 2, and 2 was drawn too ([#1579](https://github.com/altqx/hikari/issues/1579) contact sheets). At 2 the extra detail fills in (the waveform's bars, the film's perforations, the mux stripes) and the icon reads heavier than its title.

## Neighbours

Render new icons beside `open-subtitles`, `settings`, `layout` and `tool-clip-vector`.
