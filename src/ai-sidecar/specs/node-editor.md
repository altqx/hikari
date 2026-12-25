# HikariSub Node Editor Reference Specification

A node-effect graph transforms karaoke Lines (`target: "karaoke"`, default) or ordinary Lines (`target: "lines"`, typesetting graphs) into deterministic, cached ASS Lines. Always read `hikari://nodes/catalogue` for the exact live list of node IDs, ports, parameter schemas, and defaults.

## Graph JSON Schema (`format: 1`)

```json
{
  "format": 1,
  "seed": 0,
  "allStyles": false,
  "target": "karaoke",
  "nodes": [
    { "id": "syl", "type": "units.for_each", "fields": { "unit": "syl" }, "at": [120, 40] },
    { "id": "emit", "type": "output.emit" }
  ],
  "wires": [
    { "from": "syl.units", "to": "emit.units" }
  ]
}
```

- **Top-level keys:** `format` (must be `1`), `seed` (integer, seeds `math.random`, `units.particles`, procedural textures), `allStyles` (bool), `target` (`"karaoke"` | `"lines"`), `nodes`, `wires`, optional `sources` (line refs for `target: "lines"`), `skip` (line refs excluded from `karaoke`), `frames` (canvas boxes). Unknown keys are rejected.
- **Node keys:** `id` (`[A-Za-z0-9_-]+`, unique), `type` (catalogue ID or `plugin:<plugin>/<node>`), optional `fields` (typed constants only), `at: [x, y]`, `bypass: true`, `collapsed: true`, `shown: [...]`.
- **Wiring rules:** Each wire connects `from: "<node>.<output>"` to `to: "<node>.<input>"`. A wired input overrides the field of the same name. One incoming wire per input; no cycles.
- **Port types:** `Number`, `Text`, `Colour` (`#RRGGBB`), `Alpha` (`0`–`255`), `Time` (ms), `Point` (`[x, y]`), `Tags` (override tags without `{}`), `Drawing` (ASS vector drawing), `Bool`, `Units`, `Texture`. `Number`, `Time`, and `Alpha` connect freely to one another; all other types connect only to themselves.

## Procedural Textures & `textures.image` (`#1626`)

Because libass has no raster image fill, `Texture` carries a sampling recipe (0..1 scalar field) traced into portable vector drawings by `units.texture_levels` or `drawings.trace`:

| Node | Purpose | Key Fields / Defaults |
|---|---|---|
| `textures.noise` | Seeded fBm gradient/value noise (`time` evolves 3rd axis) | `kind: "gradient"\|"value"`, `size: 120`, `octaves: 3`, `roughness: 0.5`, `detail: 2`, `period: 1000`, `seed: 0`, `scope: "graph"`, `space: "screen"\|"unit"` |
| `textures.pattern` | Exact geometric patterns | `shape: "stripes"\|"checkers"\|"rings"\|"linear"\|"radial"`, `size: 40`, `angle: 0`, `ratio: 0.5`, `from`, `to`, `space` |
| `textures.cells` | Worley/Voronoi cellular field | `size: 80`, `jitter: 1`, `output: "distance"\|"edge"\|"cell"`, `seed`, `scope`, `space` |
| `textures.mix` | Blend two textures | `op: "mix"\|"add"\|"multiply"\|"minimum"\|"maximum"`, `amount: 0.5` |
| `textures.adjust` | Remap & invert `[low, high] -> [0, 1]` | `low: 0`, `high: 1`, `invert: false` |
| `textures.sample` | Sample texture at `point` -> `value` (0..1) | — |
| `textures.image` | Sample raster image (PNG/JPEG/WebP/GIF/BMP) into a `Texture` for vector tracing | `file` (relative path; `.hss` stores `<rel-path> <sha256>`), `offset`, `scale: 100` (%), `channel: "luma"\|"alpha"\|"red"\|"green"\|"blue"`, `repeat: "none"\|"tile"`, `space: "screen"\|"unit"` |
| `units.texture_levels` | Quantize texture into `levels` (2–16) drawings/clips + colours | `levels: 4`, `colours`, `region: "line"\|"unit"\|"frame"`, `padding: 0`, `cell: 4`, `tolerance: 1`, `mode: "smooth"\|"blocky"`, `layers: "stacked"\|"banded"`, `scale: 1` |
| `drawings.trace` | Single-threshold vector outline (`threshold: 0.5`) | `threshold`, `region`, `padding`, `cell`, `tolerance`, `mode`, `scale` |

**`textures.image` invariants (`#1626`):**
- Paths must be relative and confined to the Project folder (or the document's folder outside a Project). Absolute paths and `..` escapes are rejected.
- Limits: file ≤ 64 MB, dimensions ≤ 8192 px/side, total pixels ≤ 16,777,216 (16M), generated Line ≤ 256 KB.
- Cache keys include the image's on-disk SHA-256 so image edits invalidate automatically.
- Cannot export to karaoke template lines (`reads an image file, which the templater can't`).

## Modifiers, `output.build`, and `tags.move` `path_expression`

- **`output.build`**: Combines many pieces into one Line (`per: "line"|"unit"`, `scope`, `seed`), outputting `units`, `piece_start`, and `piece_end` (ms offsets from built Line start for `\t`).
- **`tags.move`**:
  - `mode: "line"` emits `\move`. With `relative: true`, `from`/`to` are offsets rotated by `rotation` (°) and scaled by `scale` (%).
  - `mode: "pieces"` (valid only inside `output.build`): moves each piece independently via `\1a&HFF&\3a&HFF&\bord0` + `\4c`/`\4a` + `\xshad`/`\yshad` animated with `\t` steps (`timing: "by_length"|"even"`). Pieces cannot carry their own border, shadow, or `\blur > 0`.
  - **`path`**: comma-separated control points `x1, y1, x2, y2, ...` (≥ 2 points).
  - **`path_expression`**: Lua 5.1 expression returning `x, y` given `t` (`0..1`), `index`, `count`, and `u` (unit info table: `u.x`, `u.y`, `u.left`, `u.width`, `u.start`, `u.duration`, `u.i`, `u.text`, ...). Runs under the Lua trust bar with base, `string` (no `dump`), `table`, `math`, `bit` only.
- **`units.for_each` (`keep_tags: true`)** & **`units.source_tags`**: Preserve and read the source Line's first override block and inline tags; graph-emitted tags override matching source tags.
- **`tags.tags`**: Multi-tag node exposing chosen rows as typed input ports.

## Groups & Lua Nodes

- **Groups (`groups.group`, `groups.input`, `groups.output`):** Encapsulate reusable subgraphs; inlined before evaluation so output is identical to ungrouped nodes.
- **Lua (`lua.code` and `plugin:<id>/<node>`):** Runs in OS-sandboxed `hikari-lua-helper` (`HikariSub.Lua.Nodes`, no network/FS/FFI/`io`/`os`/`require`/`math.random`), fresh globals per row, 10 s batch timeout. `lua.code` requires document Lua trust; plugin nodes use installed plugin trust.

## `.hss` Embedding vs `.ass` Storage

- **In `.hss`:** Stored as a `[graph id] Name` block with `style:`, optional `seed:`, and 2-space indented JSON `body:`. Line references in `sources`/`skip` carry persistent `.hss` `id`. The `.hss` document recompiles graphs automatically on save/edit (`effects_apply` returns `applies_itself`; `effects_save` is sufficient).
- **In `.ass`:** Stored as a `Comment` Line with `Effect: graph <name>`, `Style: <target style>`, and compact JSON in `Text`. Generated Lines carry `Effect: fx <name>`. Run `effects_save` then `effects_apply`.

## Authoring & Validation Workflow

1. Read `hikari://nodes/catalogue` (or call `nodes_catalogue`).
2. Build/modify step-by-step via `effects_edit` (validates without mutating the document).
3. Check with `nodes_validate` and `effects_preview`.
4. Persist with `effects_save` (and `effects_apply` for `.ass`). Inspect frames with `video_frame`.
