---
name: hss-authoring
description: Reading, authoring, and debugging HikariSub Source (.hss v1) files, including headers, stable base32 IDs, includes, styles, groups, karaoke, notes, chapters, generators ([template], [graph], [effect], [motion]), [change] overrides, and [mux] recipes.
---

# `.hss` Authoring

`.hss` is HikariSub's native plain-text source format (UTF-8, LF, no BOM). Generated Lines are build output and are never saved in the file. Read `hikari://spec/hss` for the full grammar and [block recipes](references/blocks.md) for worked examples.

## Steps

1. **Inspect live `.hss` state first.** Read `hikari://document/hss` (or `hikari://documents/{id}/hss` and `hikari://documents/{id}/blocks`) to see the live serialized source, every parsed block with its stable ID, and live `hikari-hss-compile` + graph diagnostics.
2. **Respect `.hss` structure and IDs:**
   - Line 1 is `HikariSub Source 1`, followed by header fields (`seed:` is always written; `playres:`, `video:`, `include:`, `font-file:`, `graphic-file:` are omitted at defaults).
   - IDs are 8–16 lowercase base32 characters (`[a-z2-7]`), unique across all block kinds in the file. Never reuse an ID when creating a new block; copy/paste always requires fresh IDs.
   - Blocks are separated by blank lines. Indented body lines use exactly two leading spaces after `key:`.
   - Comments start with `#` in column 1; a comment directly above a block moves with it.
3. **Follow generator and include rules:**
   - One generator per source Line (`[effect]` > `[motion]` > `[graph]`); never attach two generators to the same Line.
   - Do not hand-edit generated Lines; edit the generator block (`[template]`, `[graph]`, `[effect]`, `[motion]`) or record an explicit `[change]` override.
   - All paths (`include:`, `video:`, `font-file:`, `graphic-file:`, `textures.image`) must be relative `/` paths inside the Project/document folder. `font-file:`, `graphic-file:`, and `[graph]` `textures.image` store `<relative-path> <sha256>`.
   - Chapters in included files are dropped; put `[edition]` and `[chapter]` blocks in the episode file. Put shared styles and series `[mux]` recipes in an included `series.hss`.
4. **Verify diagnostics immediately.** Re-read `hikari://documents/{id}/diagnostics` (or `hikari://document/hss`) after changes and resolve every parse, dangling-reference, duplicate-generator, include, or graph diagnostic.

## Rules

- Never use absolute paths or `..` escapes outside the Project root.
- Never put generated `\k` output or `fx` lines into `@id` blocks; keep timed songs in `[karaoke id]` blocks.
- Keep `> text` as the last item of every `@id` Line and `[change]` block.
- Over external MCP, `hss_patch`, `document_apply` (and `document_script`), and `project_open_document` are available (with edits landing in the review queue); direct file writes/exports (`files_write`, `document_export`) and `effects_save` require in-app agent mode or CLI.
- For `.hss` graphs, edit `[graph]` blocks via `hss_patch` over external MCP; in in-app agent mode, `effects_save` recompiles automatically — do not call `effects_apply` (it returns `applies_itself`).
