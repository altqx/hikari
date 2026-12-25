---
name: node-editor
description: Authoring, editing, and debugging HikariSub Node Effect graphs for karaoke and typesetting, including procedural textures, textures.image vector tracing (#1626), output.build, tags.move path_expression, groups, and .hss [graph] blocks.
---

# Node Editor

Node Effect graphs generate deterministic, cached ASS Lines from karaoke (`target: "karaoke"`) or selected ordinary Lines (`target: "lines"`). Read `hikari://nodes/catalogue` for the live node schema (zero drift), `hikari://spec/node-editor` for full rules, and [textures, modifiers & debugging](references/textures-and-modifiers.md) for wiring patterns.

## Steps

1. **Inspect the live catalogue and existing graphs.**
   - Read `hikari://nodes/catalogue` (or activate `effects` via `search_tools` and call `nodes_catalogue`) before choosing any node `type`, port name, or field default.
   - Call `effects_graphs` / `effects_graph` to inspect existing graphs in the Document.
2. **Build and validate iteratively with `effects_edit`.**
   - Start from an empty graph (`{ "format": 1, "seed": 0, "nodes": [], "wires": [] }`) or an existing graph.
   - Always begin a chain with `units.for_each` (`unit: "line" | "syl" | "char" | "furi"`) and end with `output.emit` (optionally via `output.build` to combine many pieces into one Line).
   - Call `nodes_validate` on the graph and fix every reported `{ node, port, message }` problem before previewing.
3. **Preview and verify output.**
   - Call `effects_preview` on a representative source Line to inspect generated ASS Lines, timing, and byte size (every generated Line must stay ≤ 256 KB).
4. **Save and apply:**
   - Call `effects_save` to store the graph (`[graph]` block in `.hss`, or `Comment` with `Effect: graph <name>` in `.ass`).
   - On `.ass`, call `effects_apply` to generate the `fx <name>` Lines. On `.hss`, skip `effects_apply` — `.hss` recompiles automatically on edit (`effects_apply` returns `applies_itself`).
   - Verify visually with `video_frame`.

## Rules

- Never invent node types or port names: check `hikari://nodes/catalogue` every time.
- Remember port rules: `Number`, `Time`, and `Alpha` connect interchangeably; all other types (`Text`, `Colour`, `Point`, `Tags`, `Drawing`, `Bool`, `Units`, `Texture`) connect only to themselves.
- For `textures.image` (`#1626`), use a relative path inside the Project/document folder, keep images ≤ 64 MB / ≤ 8192 px / ≤ 16M pixels, and tune `levels`, `cell`, `tolerance`, and `region` (`unit` or `line`) so every traced Line stays well under 256 KB.
- `tags.move` in `mode: "pieces"` only works inside `output.build`, and pieces cannot have their own border, shadow, or `\blur > 0`.
- `lua.code` and `tags.move` `path_expression` require the user to trust the Document's Lua before preview/apply runs.
