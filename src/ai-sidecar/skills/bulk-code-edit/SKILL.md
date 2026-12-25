---
name: bulk-code-edit
description: Performing bulk, programmatic, or repetitive edits across many subtitle Lines cleanly and deterministically. Use it for timing shifts, regex or ASS tag rewrites across dozens or hundreds of Lines, style migrations, CPS audits, and choosing between document_apply, typeset_hydra, and Lua automation_run.
---

# Bulk & Programmatic Editing

Choose the fastest deterministic path that keeps edits atomic, reviewable, and free of tag corruption. See [batch patterns and tag safety](references/patterns.md) for concrete recipes.

## Steps

1. **Scope before editing.** Read `hikari://documents/{id}/styles`, `hikari://documents/{id}/info`, and filtered slices via `lines_find` (by `style`, `actor`, `effect`, `from`/`to`, or `regex`) rather than loading the entire script when only a subset is affected.
2. **Pick the right tool for the edit size:**
   - **Single tag across many Lines** (e.g. `\blur`, `\bord`, `\1c`, `\fax` set/add/multiply/gradient): activate `typeset` via `search_tools` and call `typeset_hydra`, then commit with `document_apply`.
   - **Position/clip/origin shift across many Lines:** use `typeset_shift` so `\pos`, `\move`, `\org`, and `\clip` move together.
   - **Structured batch edits (up to ~50 Lines per pass):** batch into one `document_apply` transaction with the current `revision` and a clear undo `name`.
   - **Complex multi-hundred-line transforms or custom math/filtering:** activate `automation` via `search_tools` and write a concise, self-contained `automation_run` Lua macro (note: every run asks the user to review and approve the script first).
3. **Preserve document invariants.** Never drop `{...}` override blocks, `\N` breaks, or `.hss` generated/included Lines (`kind: "generated"`, `"group"`, `"template"`, or non-null `includedFrom` in `lines_list`).
4. **Verify after applying.** Re-read a sample of modified Lines with `lines_get`, check `hikari://documents/{id}/diagnostics` (and `problems_list`), and spot-check a frame with `video_frame` when visual tags changed.

## Rules

- Always pass the latest `revision` to `document_apply`; on `stale_revision`, re-read affected Lines before retrying.
- Never rewrite `text` on Lines in Translation mode when the user asked to edit the translation — write `translation` only.
- Skip `comment: true` Lines and generated Lines (`generatedFrom != null`) unless explicitly targeted.
- Group related edits into one atomic `document_apply` call with a descriptive `name` so the user can Keep or Undo cleanly.
