---
name: episode-swarm
description: Full-episode $swarm for Honya localization, TLC, typesetting, karaoke, clip QC & MKV mux.
---

# Episode Swarm

Run a multi-stage, `$swarm`-structured episode production using disjoint `SwarmScope` leases, zero-cost sleeping workers, `#seq` `@mention` handoffs, and atomic `AiReview` undo. Read [specialist roles & model pinning](references/roles.md), [Honya bible & audit protocol](references/honya-protocol.md), and [workflow stages, QA clips & monitor](references/workflow-and-qa.md) as each stage activates.

## Built-in Agent vs External MCP Clients

- **Built-in HikariSub Agent (`$swarm`):** Has access to coordinator tools (`swarm_title`, `swarm_plan_update`), scoped worker leases (`HonyaFilesScope`, `LineFieldScope`, `SignBlockScope`, `MuxOutputScope`), and `#channel` `@mention` handoffs described below.
- **External MCP Clients (Claude Desktop, Codex, Cursor, etc.):** Do **not** expose `swarm_*` coordinator tools or lease primitives; do not try to call `swarm_title` or `swarm_plan_update`. Instead, run the same staged pipeline directly using standard MCP tools and resources:
  - Inspect: `hikari://media/active`, `hikari://documents/{id}/info`, `hikari://documents/{id}/diagnostics`, `hikari://fonts/active`, `project_status`, `lines_list`, `blocks_list`.
  - Edit & validate: `document_apply` / `document_script` (for dialogue/timing), `hss_check` / `hss_patch` / `hss_convert` (for `.hss`), `document_reload` (clean reload after external disk edits).
  - QA & preview: `qc_audit`, `spelling_check`, `grammar_check`, `fonts_audit`, `fonts_search`, `typeset_check`, `karaoke_check`, `video_frame`, `media_burn_clip`, `mux_plan`, plus read-only `dryRun: true` previews on `document_export`, `document_resample`, `fonts_collect`, and `timing_*`.

## Stages

1. **Inspect & Plan (`coordinator`).**
   - Read `hikari://media/active`, `hikari://documents/{id}/info`, `hikari://documents/{id}/diagnostics`, `hikari://fonts/active`, and `lines_list` / `blocks_list`.
   - Call `swarm_title` and `swarm_plan_update` with the six work-item groups (`Translation`, `TLC`, `Typesetting`, `Timing`, `QC`, `Mux`) and act/scene task slices.
2. **Lock Honya Bible (`glossary-bible`).**
   - Spawn `glossary-bible` (`HonyaFilesScope`) on `#bible` to read and lock `PROJECT.md`, `GLOSSARY.md`, `CHARACTERS.md`, and `STYLE.md`, resolve conflicts, and post on `#bible` that no conflict is open.
3. **Parallel Production (`honya-translator-1..N`, `typesetter-1..N`, optional `karaoke-kfx`).**
   - Shard translators by act/scene with strictly disjoint `LineFieldScope` leases (`fields: ["text"]` or `["translation", "unconfirmed"]`); every translated line must pass `auditLine` against the locked bible.
   - Shard typesetters by sign/scene with disjoint `SignBlockScope` leases (`hss_check`/`hss_patch`, `typeset_*`, `effects_*` including `textures.image`); never mutate dialogue lines.
   - Run optional `karaoke-kfx` on OP/ED `SignBlockScope` layers.
4. **TLC & Visual Burned-Clip QA (`tlc-editor`, `qc-verifier`).**
   - Retire completed translator shards before waking `tlc-editor` for whole-episode coherence, phrasing, and CPS polish (preserving timing and locked glossary terms).
   - Run read-only `qc-verifier` with `problems_list`, `typeset_check`, `karaoke_check`, `video_frame`, and `media_burn_clip` (using raw video+audio models like `gpt-6.3-astra` / Gemini 2.5/3.x/4.x, or Claude filmstrip fallback), posting `Screenshot:` and `Clip:` artifacts to `#qa`.
5. **Font Audit & MKV Mux (`muxer`).**
   - Once visual QA artifacts are approved and Honya audit is clean, wake `muxer` (`MuxOutputScope`) to run read-only `fonts_audit` / `fonts_check_coverage` and `mux_plan` (plus `mux_cut` / `mux_run` on granted outputs once approved; `@coordinator` runs workspace `fonts_collect` if a separate collected font directory is requested), then mark the swarm `[done]`.

## Hard Rules

- **Strict scope isolation:** Never assign overlapping writable `SwarmScope`s to live workers. HikariSub refuses a write outside a worker's scope, and keeps each worker's edits as review changes of its own.
- **Mode & budget ceiling:** Workers never exceed the coordinator's `AgentMode` or shared token/cost budget; sleeping `waiting` workers consume zero turns until `@mentioned`.
- **Honya authority:** Only `glossary-bible` edits Honya project files; translators and typesetters escalate new terms on `#bible` so signs and dialogue never diverge.
- **Visual proof:** Every sign or animated effect goes to `#qa` as `Screenshot: hikari://clips/{id} | @MM:SS.mmm L<id> <caption>` or `Clip: hikari://clips/{id} | @MM:SS.mmm L<id> <caption>`.
- **Optional stall monitor:** Keep `monitor` read-only; it pings only the single member who can unstick an idle swarm and goes dormant once idle or `[done]`.
