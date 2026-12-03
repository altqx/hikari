# Procedural textures in the node effects editor

Researched 2026-12-03 for [#1623](https://github.com/altqx/hikari/issues/1623) (beta.7). The card asks for nodes that make seeded patterns (noise, cells, fBm, stripes, checkers, gradients) and use them to fill text, shapes or clips. This note covers:

- what a texture can become in an ASS file, checked in libass and xy-VSFilter source;
- which pattern algorithms to use, their licences and patents, and how they stay byte-identical;
- how a pattern turns into drawings, and how big those drawings get;
- how the nodes fit the engine, its scoped randomness and the templater export (Q822);
- moving textures;
- what to leave for later cards.

It ends with open questions. It does not decide them.

Sources read:

- **HikariSub `origin/main` at `f47724e58`** (2026-12-03), read with `git archive`. The local `main` checkout is at `a6d62e58e` and is too old. Paths such as `src/application/node_effects.cpp:129` refer to `f47724e58`. The math set (`node_math.*`) is not on main yet; it is read from branch `w9-ne1-1436p6a1` at `ca04c55af`. There is no `node_random.*` on either.
- **libass 0.17.5**, commit `4a05d8127f`, the copy in `Thirdparty/libass` (clean, untracked). Links point to the `0.17.5` tag. I also checked `ass_parse.c` on libass `master` at `841c52561c` (2026-11-21).
- **xy-VSFilter** (pinterf fork, v3.2.0.810, branch `xy_sub_filter_rc5`), the copy in `Thirdparty/xy-VSFilter-xy_sub_filter_rc5` (untracked, one squashed commit). Its paths are given as `RTS.cpp:765`, under `src/subtitles/`.
- Papers by DOI (metadata checked on Crossref), Perlin's reference code page, the simplex patent on Google Patents, the OpenSimplex2 licence, LuaJIT's and Lua BitOp's docs, the C11 draft N1570, and the Aegisub manual. The list is at the end.

## 0. Summary

- **A texture becomes vector drawings.** The renderers HikariSub targets have no image fill. libass has no `\1img` (0.17.5 and current master); neither does xy-VSFilter. Only VSFilterMod and forks have it.
- **Two output forms work everywhere.** (a) A drawing Line per level, stacked, for shapes and backgrounds. (b) The text Line repeated once per level, each copy with `\clip(<level drawing>)` and the level's colour, for text. Both need N Lines for N levels, not one Line per cell.
- **Clips are hard-edged.** `\blur` does not soften a vector clip in libass or xy-VSFilter, and a vector clip can't be animated. Soft textures need drawings.
- **Algorithms:** improved gradient noise (Perlin 2002), value noise, Worley cells, fBm as octaves of either, and exact patterns (stripes, checkers, rings, gradients). All can be written with `+ − × ÷`, `floor`, comparisons and table lookups. That makes them bit-identical in C++ (built without FP contraction) and in LuaJIT (FMA off by default). Simplex is not needed first; its patent is expired anyway.
- **Geometry:** sample on a grid, quantise into N levels, trace with marching squares, simplify with Ramer–Douglas–Peucker, write integer coordinates. After simplification the size follows the pattern's detail, not the grid. For a full 1920×1080 frame, 4 levels cost about 7–40 KB with 240 px features and 13–180 KB with 60 px features. A 900×80 Line box costs 1–6 KB.
- **Engine fit:** a new `Texture` port type (a recipe, not pixels), source nodes under a new `textures` category, `textures.sample` (Point → Number), and `units.texture_levels` (one element per level, with `drawing`, `clip` and `colour`), shaped like `clip_gradient`. Scope defaults to **The graph's seed**, so a texture is continuous across Lines. Everything except a texture intersected through Combine drawings can export to templater Lua, byte for byte, through the part 6 runtime.
- **Animation:** time as the third noise dimension works but needs one Line per level per frame step. Scrolling a still texture costs almost nothing for drawing Lines, and is impossible through a clip.

## 1. What a texture can become in ASS output

### 1.1 Drawings (`\p`)

- **Parsing.** libass reads each coordinate as a double and stores it in 26.6 fixed point with `lrint(x * 64)` ([ass_drawing.c:61-66], [ass_utils.h:223-226]). xy-VSFilter also reads a double and stores `wcstod(...) * 64` in a `LONG`, which truncates rather than rounds (`RTS.cpp:765-770`). Fractional coordinates therefore round differently in the two renderers. Integer coordinates avoid the difference.
- **Scale.** Both divide by 2^(p−1): libass with `lshiftwrapi(1, drawing_scale - 1)` ([ass_render.c:1188-1191]); xy-VSFilter with `m_scalex/(1<<(m_nPolygon-1))` (`RTS.cpp:2028-2029`). The Aegisub manual says the same: `\p4` is 8× the resolution ([Aegisub tags]). So `\p3` gives quarter-pixel steps with integer numbers in the text.
- **Coordinate limit.** libass refuses any point beyond `OUTLINE_MAX` = 2^28 − 1 in 1/64 units, about ±4.19 million drawing units ([ass_outline.h:86-88], [ass_outline.c:279-283]). A failed point fails the whole drawing. This never matters for a frame-sized texture. xy-VSFilter has no explicit check; a 32-bit `LONG` holds about ±33.5 million drawing units before overflow (derived, not tested).
- **Cache.** libass keys the parsed outline on the drawing's full text ([ass_render.c:1181-1184], [ass_cache.c:214-224]) and parses it once ([ass_render.c:1257-1266]). The bitmap cache keys on that outline, the transform and the sub-pixel phase: 3 bits per axis, so at most 64 bitmaps per outline under pure translation ([ass_render.c:42-47], [ass_render.c:636-645]). Default limits are 10 000 outlines and 128 MiB of bitmaps ([ass_render.h:43-47]). A full-frame 8-bit bitmap is about 2 MiB, so roughly 60 of them fit.
- **Per-Line cost.** Every Line is parsed, laid out and composited on every frame it is visible. One drawing holding many sub-shapes is one outline and one rasterisation. The same shapes as separate Lines cost a layout and a bitmap each. A texture should be few large drawings, not many small Lines.
- **Fill rule.** HikariSub's Combine drawings already fills nonzero, as libass does ([node-effects.md:110]). I did not confirm xy-VSFilter's fill rule. Loops that never cross and wind correctly (holes opposite to their outer loop) fill the same under nonzero and even-odd. Marching squares gives such loops when it keeps the inside on one side.

### 1.2 Vector clips (`\clip`, `\iclip`)

- **Support.** Both renderers take `\clip(drawing)` and `\clip(scale, drawing)`, and the same for `\iclip` ([ass_parse.c:214-229], [ass_parse.c:405-424], [ass_parse.c:729-748]; `RTS.cpp:2328-2345`). The scale works as `\p`'s ([Aegisub tags]).
- **One per Line.** The first vector clip wins: both only set it while none is set ([ass_parse.c:421], [ass_parse.c:745]; `!sub->m_pClipper` in `RTS.cpp:2332`). A Line that already has a clip (a wipe, say) can't take a texture clip too. It needs the two drawings intersected first. Today that is Combine drawings, which has no template form ([node-effects.md:111]).
- **Not animatable.** Only rectangle clips interpolate in `\t` ([ass_parse.c:729-744]; the Aegisub manual: "the vector drawing clip can not be animated with `\t`" [Aegisub tags]).
- **Hard edges.** libass renders the clip outline through the outline and bitmap caches and multiplies it into each image after blur ([ass_render.c:700-730], [ass_render.c:766-800]). The clip key has no blur, so `\blur` and `\be` never soften it. xy-VSFilter paints the clip with `PaintBody` and no blur either (`RTS.cpp:954-974`).
- **Sharing.** The clip outline is keyed on its text, like a drawing ([ass_render.c:707-709]). If every Line of a karaoke Line carries the same clip text, libass parses and rasterises it once per frame for all of them. I did not confirm whether xy-VSFilter shares clip masks across Lines; it builds a `CClipper` per Line (`RTS.cpp:942-948`).

### 1.3 Strips and cells as Lines

`units.clip_gradient` already cuts a unit's box into rectangle strips, one element (and so one Line) per strip, each with a rectangle `\clip` and a colour ([node-effects.md:86], `src/application/node_effects.cpp:742-766`, `src/application/node_catalogue.cpp:102-113`). A 2D texture done the same way needs one Line per cell: 32 400 Lines for 8 px cells over 1920×1080, 8 160 for 16 px (section 3.3). That is fine for a 4×4 grid on one syllable and impossible for a background. It is the right form only when each cell must move on its own (a mosaic that breaks apart), and then Build (part 6) can gather the pieces into fewer Lines.

### 1.4 Image fills

- libass 0.17.5 and libass master parse no `img` tag (no match in [ass_parse.c] at either commit). xy-VSFilter has none (`RTS.cpp` tag map, lines 1711-1743).
- VSFilterMod has `\$img(path[,xoffset,yoffset])`, a repeated PNG fill, taking images from the script's `[Graphics]` section or Matroska attachments first ([VSFilterMod README]).
- A libass fork, libassmod, adds `\1img`–`\4img` with images the host registers, and warns its output "is not guaranteed to match VSFilterMod" ([libassmod README]).
- So an image fill renders in no mainstream player. See section 6.

### 1.5 Softening and alpha

- `\blur` is clamped to 0–100 in libass ([ass_parse.c:425-434], [ass_parse.h:24]) and `\be` to 127 ([ass_parse.c:32], [ass_parse.c:812-821]). xy-VSFilter clamps `\blur` at 0 from below and does not clamp `\be` at parse time (`RTS.cpp:2291-2319`). The Aegisub manual warns that high `\blur` costs a lot of CPU ([Aegisub tags]).
- Blur applies to drawings, not to clips (1.2). Soft texture edges need drawing Lines.
- Alpha per level works, but stacked translucent levels compound (3.2).

### 1.6 Comparison

| Form | libass | xy-VSFilter | Lines for N levels | Soft edges | Export to templater |
|---|---|---|---|---|---|
| Drawing per level | yes | yes | N per region | yes, `\blur` | yes (4.5) |
| Text + `\clip` per level | yes | yes | N per text Line | no | yes |
| Text ∩ level via Combine | yes | yes | N | yes | no, Combine has no template form |
| Cells as Lines | yes | yes | one per cell | yes | as `clip_gradient`, no today |
| `\1img` | no | no | 1 | n/a | n/a |

## 2. Pattern algorithms

### 2.1 The candidates

| Pattern | Primary source | Licence / patent | Operations it needs |
|---|---|---|---|
| Gradient noise, improved | Perlin, "Improving noise", 2002 [Perlin 2002]; reference Java [Perlin ref] | Paper; the reference code says "COPYRIGHT 2002 KEN PERLIN" and gives no licence. Write our own from the paper. No patent found (unconfirmed). | quintic fade 6t⁵−15t⁴+10t³, lerp, a 256-entry permutation, gradients with components 0 and ±1 |
| Value noise | Perlin 1985 lattice noise [Perlin 1985] | No patent found (unconfirmed) | hash per lattice point, fade, lerp |
| Simplex | Perlin's patent US 6,867,776 [US6867776] | Claims 1–6 cover 3 or more dimensions only; Google Patents lists it "Expired - Lifetime", anticipated expiry 2022-01-08 (its own caveat: not a legal conclusion) | skew/unskew constants, radial falloff |
| OpenSimplex2 | KdotJPG/OpenSimplex2 [OpenSimplex2 licence] | CC0 1.0 | as simplex |
| Cells (Worley) | Worley, "A cellular texture basis function", 1996 [Worley 1996] | No patent found (unconfirmed) | jittered feature point per cell, squared distances, comparisons |
| fBm | Octave sums, as Perlin's turbulence [Perlin 1985] | none | a loop over octaves |
| Stripes, checkers, rings, linear/radial gradients | none needed | none | floor, comparisons; rings and radial need a square root |

Recommendation: gradient noise (improved, in 3D so time can be the third axis), value noise, cells and the exact patterns first. Simplex and OpenSimplex2 add little for 2D fills and can come later.

### 2.2 Staying byte-identical

- **The rule today.** Generated Lines must be byte-identical on every platform. The engine's sources build with `-ffp-contract=off` or `/fp:precise` (`src/application/CMakeLists.txt:27-29`; [node-effects.md:291-296]). The math set rounds `sine`, `log`, `exp` and friends to millionths, because those library functions differ by platform (`node_math.cpp:40-45` on `ca04c55af`).
- **What is exact.** C11 Annex F says `+ − × ÷` and `sqrt` are the IEC 60559 operations, so they are correctly rounded, and a contracted expression is rounded once ([N1570] F.3, F.7). Trig functions are not in that list.
- **LuaJIT.** FMA fusion "is not enabled by default at any level, because it affects floating-point result accuracy" ([LuaJIT running]). `bit` works on 32-bit integers, returns signed 32-bit results, and normalises inputs up to about ±2^51 modulo 2^32 ([BitOp semantics]). Multiplication of large integers is not exact in doubles past 2^53 ([BitOp semantics]).
- **So:** write every texture with `+ − × ÷`, `floor`, comparisons and table lookups only, in the same order and grouping in C++ and Lua. Then both sides compute the same doubles. Concretely:
  - **No hash multiplications.** Build a 256-entry permutation per texture from the seed once, with the engine's seeded generator (`mix` and `unitDraw`, `src/application/node_effects.cpp:129-136` and `:170-173`; the export runtime already reproduces them in 32-bit halves, [node-effects.md:227]). Lattice hashing is then Perlin's double lookup, `perm[(perm[x & 255] + y) & 255]`.
  - **Gradients from a table** with components 0 and ±1, as Perlin 2002 does. No `sin`/`cos` of random angles.
  - **Cells compare squared distances.** F1, F2 and F2−F1 need no `sqrt` to pick a level; compare against squared thresholds. Where a distance must be output, `sqrt` is correctly rounded anyway.
  - **Constants** such as simplex's skew factor are written as literals, not computed with `math.sqrt` at run time.
  - **Positions** are rounded to whole drawing units once, with `floor(v + 0.5)`, the engine's rounding.
- **Unconfirmed:** that LuaJIT compiles `math.sqrt` to a correctly rounded instruction on every target. Avoiding it in the traced path removes the question.

## 3. Turning a texture into ASS geometry

### 3.1 Tracing

- **Sample** the texture on a grid of `cell` px over a region, plus one ring of "outside" samples so every loop closes at the region's edge.
- **Quantise** into N levels with N thresholds.
- **Trace** each level with marching squares, the 2D form of marching cubes [Lorensen 1987]. Fix the two ambiguous cases (5 and 10) with one documented rule, for example the average of the four corners. Interpolate the crossing on each edge, then round it to whole drawing units.
- **Simplify** each closed loop with Ramer–Douglas–Peucker [Ramer 1972, Douglas 1973], tolerance in px.
- **Write** each loop as `m x y l x y …` with integers at the chosen `\p` scale. String formatting of integers is the same in C++ and Lua's `%d`.
- **Exact patterns** skip tracing: stripes and checkers are rectangles or parallelograms; rings and radial gradients are polygons with a fixed number of sides.
- **Blocky** mode skips tracing too: each run of same-level cells in a row is one rectangle. It looks pixelated, on purpose.

### 3.2 Stacked or banded

- **Stacked:** level k is everything at or above threshold k. Level 1 covers the whole region, and each higher level sits on top. No seams, even with `\blur`, since each edge blurs over a solid level beneath. Translucent levels compound their alpha.
- **Banded:** level k is only what lies between threshold k and k+1. Each pixel belongs to one level, so alpha is exact. With `\blur`, both sides of every edge fade, and the background shows through as a thin seam.
- Recommend stacked by default, banded as a choice.

### 3.3 Size estimates

Measured with a throwaway script (value-noise fBm, 4 octaves, gain 0.5, 4 stacked levels at the 20/40/60/80 % quantiles, integer coordinates at `\p1`, RDP tolerance 1 px). Bytes are the drawing text of all 4 levels together. "Cells as Lines" is the Line count of section 1.3.

Full frame, 1920×1080:

| Cell | Cells as Lines | Blocky bytes | Traced bytes, raw | Traced, RDP 1 px (240 px features) | Traced, RDP 1 px (60 px features) |
|---|---|---|---|---|---|
| 4 px | 129 600 | 184 KB | 170 KB | 39 KB | 178 KB |
| 8 px | 32 400 | 92 KB | 88 KB | 36 KB | 125 KB |
| 16 px | 8 160 | 44 KB | 44 KB | 26 KB | 72 KB |
| 32 px | 2 040 | 20 KB | 21 KB | 15 KB | 34 KB |
| 64 px | 510 | 9 KB | 9 KB | 7 KB | 13 KB |

One Line box, 900×80:

| Cell | Traced, RDP 1 px (240 px features) | Traced, RDP 1 px (60 px features) | Blocky (60 px features) |
|---|---|---|---|
| 2 px | 1.4 KB | 5.8 KB | 33 KB |
| 4 px | 1.4 KB | 5.3 KB | 16 KB |
| 8 px | 1.3 KB | 4.0 KB | 8 KB |

- After RDP, size follows the pattern's detail, not the grid: halving the cell barely grows the 240 px texture. RDP at 2 px trims another 10–30 %.
- Raw traced output is never worth writing; it is as large as blocky.
- Cells (Worley) trace to near-straight edges, and RDP collapses them well. A Voronoi mosaic averages about 6 corners per cell, so about 60 bytes per cell: around 30 KB for 64 px cells over a full frame (estimate, not measured).
- A full-frame texture repeated in every syllable's Line multiplies: 400 syllable Lines × 4 levels × 30 KB is 48 MB. Cropping to the unit or Line box is what keeps files small (section 4.2, `region`).

## 4. How it fits the node engine

### 4.1 What exists

- Port types are Number, Text, Colour, Alpha, Time, Point, Tags, Drawing, Bool and Units ([node-effects.md:53]). A Drawing is its commands and its `\p` scale (`src/application/include/hikari/application/node_effects.h:37-41`).
- Drawing nodes: `shape`, `text` and `combine` ([node-effects.md:71]). Text to drawing and Combine drawings block the export ([node-effects.md:111]).
- `clip_gradient`, `array` and `particles` take units and give each unit once per strip, copy or particle ([node-effects.md:84-91]). Particles draw from the graph's seed, the node's seed and the particle's place (`src/application/node_effects.cpp:817-843`).
- Random's seed mixes the graph seed, the node's seed, its id, the Line's start and text, and then the scope's place (`src/application/node_effects.cpp:845-860`). Part 6 adds the scope **The graph's seed** and Build's own scope and seed ([node-effects.md:196-217]).
- The export runtime (part 6c) is one `code once` Line of `hk_…` functions in Lua 5.1 with `bit`, and no `ffi` ([node-effects.md:219-235]). Rectangle clips are already written in rectangle form ([node-effects.md:193]).

### 4.2 Proposed nodes

A new port type, **Texture**: a recipe (the node, its fields and its inputs), not pixels. It connects only to itself. Nothing reads it except the nodes below, which evaluate it where they need it. The catalogue only grows and the format stays 1 ([node-effects.md:120]); a new port type is add-only too, but the owner should confirm (question 1).

Source nodes, category `textures`:

| Node | Fields | Notes |
|---|---|---|
| `textures.noise` | `kind` (`gradient`, `value`), `size` (px per feature), `octaves` (1 = plain; more = fBm), `roughness` (gain, 0.5), `detail` (lacunarity, 2), `seed`, `scope`, `space` | input `time` (Time) for evolving noise (section 5); `offset` (Point) for scrolling |
| `textures.cells` | `size`, `jitter` (0–1), `output` (`distance`, `edge` = F2−F1, `cell` = one value per cell), `seed`, `scope`, `space` | `cell` gives a mosaic: flat value per cell |
| `textures.pattern` | `shape` (`stripes`, `checkers`, `rings`, `linear`, `radial`), `size`, `angle`, `ratio`, `from`, `to` | exact geometry, no seed |
| `textures.mix` | `a`, `b`, `op` (`add`, `multiply`, `minimum`, `maximum`, `mix`), `amount` | |
| `textures.adjust` | `low`, `high`, `invert`, `contrast` | remaps to 0–1 |

Readers:

| Node | Inputs → outputs | Use |
|---|---|---|
| `textures.sample` | Texture, Point → Number (0–1) | Drive any number from a texture: jitter, colour progress, alpha, size. Cheapest and most useful; probably first. |
| `units.texture_levels` | units, Texture → per level: `index`, `count`, `progress`, `drawing` (Drawing), `clip` (Tags), `colour` | Like `clip_gradient`: each unit once per level. Fields: `levels`, `colours` (gradient stops), `region` (`unit`, `line`, `frame`, `rectangle`), `padding`, `cell`, `tolerance`, `mode` (`smooth`, `blocky`), `layers` (`stacked`, `banded`), `scale` (the `\p` scale, default 1). |
| `drawings.trace` | Texture, `threshold` → Drawing | One level as a Drawing, for Combine drawings, Array's `path` or a `\clip` tag. |

How a graph uses them:

- **Fill a shape or background:** For each → Texture levels → Emit with `\p` and the level's `drawing`, colour `colour`. One Line per level per unit.
- **Fill text:** For each → Texture levels → Emit with the unit's text and tags `clip` + `\1c` from `colour`. The text repeats once per level.
- **Fill text with soft edges:** Text to drawing → Combine drawings (intersect) with `drawings.trace`. Engine only; no template form.

`region` decides size and sharing. `unit` keeps drawings small and each Line's clip unique. `line` gives every unit of a karaoke Line the same clip text, which libass parses and rasterises once (1.2). `frame` is for backgrounds only (3.3).

### 4.3 Seeds and scope

- A texture's seed mixes the graph's seed, the node's `seed` and id, as Random does, so two texture nodes never match by accident ([node-effects.md:201]).
- `scope` takes Random's four choices. The default is **The graph's seed** (`graph`), not **Each piece**: a texture lives in screen space, and the same seed on every Line keeps it continuous from Line to Line. **Each Line** and **Each unit** give each one its own pattern.
- Build's `seed` is mixed in under a Build, as for Random ([node-effects.md:217]).
- `space`: `screen` samples at script pixels, so the pattern stays put while text moves over it. `unit` samples relative to the unit's top left, so the pattern travels with it.
- The permutation is built once per (texture, seed, scope place) and cached for the run.

### 4.4 Output form

Recommend Drawing as the one geometry type, with `clip` as a convenience Tags output (`\clip(<scale>,<drawing>)`, or the rectangle form when it is one rectangle, as the engine already does). Do not add a "list of strips" type: Units already carry one element per level. Tags-only output (`\1c` per cell) is what `clip_gradient` does, and it doesn't scale to 2D (1.3).

### 4.5 Export to templater Lua

All of it except intersections through Combine drawings, under Q822's "export covers everything it can":

- The runtime gains `hk_perm(seed)`, `hk_noise3`, `hk_value3`, `hk_cells`, `hk_pattern`, `hk_trace(texture, region, levels, …)` and `hk_rdp`. Each texture node compiles to a Lua table describing its recipe, written once in the `code once` Line.
- `units.texture_levels` becomes a loop in the Build function, or a `loop N` template with `j` as the level when N is constant, as Repeat does ([node-effects.md:433]).
- Byte identity holds if section 2.2's rules hold: same operations, same order, the same seeded permutation from the runtime's existing 32-bit-half generator, integer output. Add fixtures to `tests/data/node-export/` so `KaraokePresets.BuildExportsGiveTheEngineLines` covers a noise, a cells and a pattern texture at `region` `unit` and `line` ([node-effects.md:243-250]).
- Cost in Lua: tracing a 900×80 box at 4 px is about 4 600 samples × octaves. Small. A full frame at 4 px is 130 000 samples per level set; the runtime should memoise by (texture, region) so a `line`-region texture is traced once per karaoke Line, not once per syllable.
- Still blocked: Combine drawings and Text to drawing, as today.

### 4.6 Node panel and preview

- The Node panel shows the texture as a small greyscale swatch over the region, with the level thresholds as bands, redrawn on edit. Fields use the part 2 controls; `scope` is the combo Random uses ([docs/ux/node-editor.md:169]).
- The panel shows the traced size next to `levels` ("4 levels · 5.3 KB per Line"). A problem at the node when one Line passes a set size (say 256 KB) keeps preview and Apply from stalling.
- The video preview is the real output through libass, as for every graph.

## 5. Moving textures

| Motion | How | Lines | Renderer cost |
|---|---|---|---|
| Scroll a drawing texture | `offset` constant; the Emit moves the level drawings with `\move` | N per unit | Outline parsed once; ≤ 64 bitmaps per level from sub-pixel phases ([ass_render.c:636-645]) |
| Scroll a clip texture | not possible: vector clips don't animate (1.2) | N per frame step | as evolving |
| Evolve (noise changes shape) | `time` into the noise's third axis, fed by Frames' `start` ([node-effects.md:64]) | N × frame steps per unit | New outline and bitmap every step; nothing caches |
| Text over a still texture | `space` `screen`; the text moves, the clip stays | N per unit | Clip shared per Line (1.2) |

- Evolving is the costly case. 4 levels × 25 steps per second × 5 s is 500 Lines per unit. At 5 KB each that is 2.5 MB per unit. A coarser `step` in Frames (every 2–4 frames) and a `unit` region keep it workable.
- Scrolling text fills (texture moving inside still text) need the text as a clip, which is Text to drawing: engine only.
- Improved noise in 3D gives time for free: the same function with z = time / period.

## 6. Out of scope, for later cards

- **Image files as fills (`\1img`).** Renders only in VSFilterMod and forks (1.4); libass, which most players use, has no image fill. HikariSub's preview runs on libass, so it could not show it either. Not worth a card now. Worth one only if libass upstream adds an image fill.
- **Image files traced to drawings.** Load a PNG, threshold or posterise it, and trace it with the same `hk_trace`. Works in every renderer, reuses this card's tracer, and gives logos and bitmaps as drawings. Worth a later card once tracing lands. It cannot export: the templater can't read images.
- **Simplex / OpenSimplex2.** Safe (patent expired, CC0 port available) but adds little for 2D fills. A small later card if users ask.
- **Domain warp** (offset a texture's coordinates by another texture). Cheap to add once `textures.mix` exists; a later card.

## Open questions for the owner

1. **May the catalogue add a port type, `Texture`?** Recommend yes. It is add-only and keeps evaluation in fixed C++ and Lua functions, instead of re-running sub-graphs per sample.
2. **Which nodes come first?** Recommend `textures.sample`, `textures.noise` (gradient and value, with fBm), `textures.pattern` and `units.texture_levels`. Then `textures.cells`, `textures.mix`, `textures.adjust` and `drawings.trace`.
3. **Default scope for textures?** Recommend **The graph's seed**, unlike Random's **Each piece**, so a texture is continuous across Lines.
4. **Default `region`?** Recommend `line` (the karaoke Line's box plus `padding`): small files, one clip shared by the Line's units.
5. **Stacked or banded by default?** Recommend stacked; banded as a `layers` choice for translucent fills.
6. **Must every texture export to templater Lua?** Recommend yes for all texture nodes, with byte-identity fixtures; Combine drawings stays the only block.
7. **Is evolving noise (time axis) in beta.7?** Recommend yes, with a size readout and a problem past a per-Line limit; scrolling drawing textures too.
8. **Size limit per generated Line?** Recommend a problem at the node above 256 KB per Line, adjustable later.
9. **Image fills and image tracing?** Recommend no card for `\1img`; one later card for tracing images into drawings, after this one ships.

## Sources

HikariSub (`origin/main` `f47724e58` unless noted):

- `docs/node-effects.md` (the contract for the engine, part 6 and the export), `docs/ux/node-editor.md`
- `src/application/node_effects.cpp`, `src/application/node_catalogue.cpp`, `src/application/include/hikari/application/node_effects.h`, `src/application/CMakeLists.txt`
- `src/application/node_math.cpp`, `src/application/include/hikari/application/node_math.h` (branch `w9-ne1-1436p6a1`, `ca04c55af`)
- Card: https://github.com/altqx/hikari/issues/1623

libass 0.17.5 (`4a05d8127f`):

- [ass_drawing.c:61-66]: https://github.com/libass/libass/blob/0.17.5/libass/ass_drawing.c#L61-L66
- [ass_utils.h:223-226]: https://github.com/libass/libass/blob/0.17.5/libass/ass_utils.h#L223-L226
- [ass_outline.h:86-88]: https://github.com/libass/libass/blob/0.17.5/libass/ass_outline.h#L86-L88
- [ass_outline.c:279-283]: https://github.com/libass/libass/blob/0.17.5/libass/ass_outline.c#L279-L283
- [ass_render.h:43-47]: https://github.com/libass/libass/blob/0.17.5/libass/ass_render.h#L43-L47
- [ass_render.c:42-47]: https://github.com/libass/libass/blob/0.17.5/libass/ass_render.c#L42-L47
- [ass_render.c:636-645]: https://github.com/libass/libass/blob/0.17.5/libass/ass_render.c#L636-L645
- [ass_render.c:700-730], [ass_render.c:707-709]: https://github.com/libass/libass/blob/0.17.5/libass/ass_render.c#L700-L730
- [ass_render.c:766-800]: https://github.com/libass/libass/blob/0.17.5/libass/ass_render.c#L766-L800
- [ass_render.c:1181-1184], [ass_render.c:1188-1191]: https://github.com/libass/libass/blob/0.17.5/libass/ass_render.c#L1181-L1192
- [ass_render.c:1257-1266]: https://github.com/libass/libass/blob/0.17.5/libass/ass_render.c#L1257-L1266
- [ass_cache.c:214-224]: https://github.com/libass/libass/blob/0.17.5/libass/ass_cache.c#L214-L224
- [ass_parse.c:32], [ass_parse.c:812-821]: https://github.com/libass/libass/blob/0.17.5/libass/ass_parse.c#L812-L821
- [ass_parse.c:214-229]: https://github.com/libass/libass/blob/0.17.5/libass/ass_parse.c#L214-L229
- [ass_parse.c:405-424], [ass_parse.c:421], [ass_parse.c:425-434]: https://github.com/libass/libass/blob/0.17.5/libass/ass_parse.c#L405-L434
- [ass_parse.c:729-748], [ass_parse.c:745]: https://github.com/libass/libass/blob/0.17.5/libass/ass_parse.c#L729-L748
- [ass_parse.h:24]: https://github.com/libass/libass/blob/0.17.5/libass/ass_parse.h#L24
- [ass_parse.c] on master `841c52561c`: https://github.com/libass/libass/blob/841c52561c39df6767e3948efa8e5307efb11f1f/libass/ass_parse.c

xy-VSFilter (local copy of https://github.com/pinterf/xy-VSFilter, branch `xy_sub_filter_rc5`, v3.2.0.810), `Thirdparty/xy-VSFilter-xy_sub_filter_rc5/src/subtitles/RTS.cpp`: lines 765-770 (coordinates), 942-948 and 954-974 (`CClipper`), 1711-1743 (tag map), 2028-2029 (`\p` scale), 2291-2319 (`\blur`, `\be`), 2328-2345 (`\clip`, `\iclip`).

Image fills:

- [VSFilterMod README]: https://github.com/altqx/VSFilterMod (fork of Masaiki/VSFilterMod)
- [libassmod README]: https://github.com/amanosatosi/libassmod

Papers (DOIs checked on Crossref):

- [Perlin 1985]: K. Perlin, "An image synthesizer", SIGGRAPH Computer Graphics 19(3), 287–296. https://doi.org/10.1145/325165.325247
- [Perlin 2002]: K. Perlin, "Improving noise", ACM TOG 21(3), 681–682. https://doi.org/10.1145/566654.566636
- [Perlin ref]: Perlin's improved noise reference Java. https://mrl.cs.nyu.edu/~perlin/noise/
- [Worley 1996]: S. Worley, "A cellular texture basis function", SIGGRAPH '96, 291–294. https://doi.org/10.1145/237170.237267
- [Lorensen 1987]: W. Lorensen, H. Cline, "Marching cubes", SIGGRAPH Computer Graphics 21(4), 163–169. https://doi.org/10.1145/37402.37422
- [Ramer 1972]: U. Ramer, "An iterative procedure for the polygonal approximation of plane curves", CGIP 1(3), 244–256. https://doi.org/10.1016/S0146-664X(72)80017-0
- [Douglas 1973]: D. Douglas, T. Peucker, "Algorithms for the reduction of the number of points required to represent a digitized line or its caricature", Cartographica 10(2), 112–122. https://doi.org/10.3138/FM57-6770-U75U-7727

Patents, licences, specs and docs:

- [US6867776]: K. Perlin, "Standard for perlin noise", US 6,867,776 B2. https://patents.google.com/patent/US6867776B2/en
- [OpenSimplex2 licence]: CC0 1.0. https://github.com/KdotJPG/OpenSimplex2/blob/master/LICENSE
- [N1570]: ISO/IEC 9899:201x draft, Annex F.3 and F.7. https://www.open-std.org/jtc1/sc22/wg14/www/docs/n1570.pdf
- [LuaJIT running]: `-O` flags and `fma`. https://luajit.org/running.html
- [BitOp semantics]: https://bitop.luajit.org/semantics.html
- [Aegisub tags]: Aegisub manual, ASS override tags. https://aegisub.org/docs/latest/ass_tags/
