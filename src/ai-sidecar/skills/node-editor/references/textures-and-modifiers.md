# Procedural Textures, `textures.image`, Modifiers & Debugging

## Procedural & Image Texture Pipelines

### 1. Tracing a Raster Image into Vector Fill (`textures.image`, `#1626`)

```
units.for_each (unit: "syl") ──► units.texture_levels ──► output.emit
                                       ▲
textures.image (file: "art/logo.png",  │
  channel: "luma", scale: 100,         │
  repeat: "none", space: "unit") ──────┘
```

- **Fill a shape / background:** Wire `texture_levels.drawing` into `output.emit.drawing` and `texture_levels.colour` into a `tags.tag` (`1c`) + `\an7\pos(0,0)`.
- **Clip text with a texture:** Wire `texture_levels.clip` into `output.emit.tags` (chain with `tags.tag` `1c` from `texture_levels.colour`) and keep unit text. Note: a Line can hold only one vector clip, and `\blur` does not soften a vector clip edge.
- **Taming Line size (256 KB hard limit):** Start with `region: "unit"` (or `"line"`), `levels: 4`, `cell: 4`, `tolerance: 1.5`, `layers: "stacked"`. If a Line exceeds 256 KB, increase `cell` or `tolerance`, reduce `levels`, switch `mode: "blocky"`, or crop to `region: "unit"`.
- **`.hss` storage:** `textures.image` `file` holds `<relative-path> <sha256>`. Export to template lines is blocked for `textures.image`.

### 2. Procedural Patterns & Combining

- Combine `textures.noise` (wire `frames.start` to `time` for evolving noise), `textures.pattern` (`stripes`, `checkers`, `rings`, `linear`, `radial`), and `textures.cells` (`distance`, `edge`, `cell`) using `textures.mix` (`mix`, `add`, `multiply`, `minimum`, `maximum`) and `textures.adjust` (`low`, `high`, `invert`).
- Use `drawings.trace` (`threshold: 0.5`) to produce a single `Drawing` suitable for `drawings.combine` (`unite`, `subtract`, `intersect`, `exclude`) or `units.array` (`path`).

## Single-Line Builds & Moving Pieces (`output.build` + `tags.move`)

- Wire `units.for_each` -> (`units.repeat` / `units.particles` / `units.array`) -> `output.build` (`per: "line"` or `"unit"`) -> `output.emit`.
- Inside `output.build`, wire `tags.move` with `mode: "pieces"` to animate each piece via its shadow (`\1a&HFF&\3a&HFF&\bord0\4c...\xshad\yshad` + `\t`).
- Either pass `path: "x1, y1, x2, y2, ..."` or a Lua 5.1 `path_expression` returning `x, y`:
  `u.x + 120 * t, u.y - 40 * math.sin(t * math.pi)`
  Available variables: `t` (`0..1`), `index`, `count`, `u` (`u.x`, `u.y`, `u.left`, `u.width`, `u.start`, `u.duration`, `u.i`, `u.text`), and `math`.

## Common Validation & Runtime Failures

| Problem | Cause & Fix |
|---|---|
| Unit-bound value read outside its chain | A `units.info` or `repeat.j` feeds an Emit on a different `for_each` chain — keep each value wired inside its own chain. |
| `Move` in `pieces` mode failed | Must be downstream of `output.build`, and piece tags must not set `\bord > 0`, `\shad > 0`, or `\blur > 0`. |
| `audio.peaks` gives 0 | No audio open or still loading — open audio or check `hikari://media/active`. |
| `textures.image` refused | Path is absolute, escapes project folder, exceeds 64 MB / 8192 px / 16M px, or file missing. |
| `Generated Line exceeds 256 KB` | Coarsen `cell`/`tolerance`, lower `levels`, or switch `region` from `frame` to `line`/`unit`. |
| `runs only once you trust this Document's Lua` | `lua.code` or `path_expression` needs user trust in the editor bar; avoid Lua when catalogue nodes suffice. |
