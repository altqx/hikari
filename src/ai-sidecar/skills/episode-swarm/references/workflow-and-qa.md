# Episode Swarm Workflow Stages, Visual QA Timeline & Recovery

## `plan.json` Work-Item Groups

Initialize `swarm_plan_update` with these six canonical groups so the GPUI Swarm Overview renders structured progress:

1. `translation` (`Translation`) — Honya bible lock + Act 1..N sharded dialogue passes.
2. `tlc` (`TLC`) — Whole-episode coherence, phrasing, honorific, and CPS pass.
3. `typesetting` (`Typesetting`) — Sharded onscreen signs, `.hss` blocks, node-effects, and OP/ED karaoke.
4. `timing` (`Timing`) — Keyframe snapping, lead-in/out, overlap fixes, and syllable/forced alignment checks.
5. `qc` (`QC`) — Automated checks (`problems_list`, `typeset_check`, `karaoke_check`) + burned-clip visual QA.
6. `mux` (`Mux`) — Font audit, `mux_plan`, and verified MKV output (with coordinator `fonts_collect` when requested).

Keep task statuses accurate (`pending` -> `in_progress` -> `done` / `blocked` / `failed`) as each worker reports on the board.

## Stage-by-Stage Handoff Protocol

### Stage 0 — Inspect & Shard (`coordinator`)
1. Inspect `hikari://media/active`, `hikari://documents/{id}/info`, `hikari://documents/{id}/diagnostics`, `hikari://fonts/active`, and `lines_list`.
2. Partition dialogue lines by natural scene gaps or act breaks into disjoint `[startLine, endLine]` ranges (typically 2–4 shards of 80–180 lines each).
3. Partition signs by scene/block/style into disjoint `SignBlockScope` leases.
4. Set title and initial `plan.json` via `swarm_title` and `swarm_plan_update`.

### Stage 1 — Glossary Bible Lock (`glossary-bible`)
1. Spawn `glossary-bible` with `HonyaFilesScope` and wait for its `#bible` lock summary.
2. Wake translators once that summary reports no open conflict.

### Stage 2 — Concurrent Translation, Typesetting & Karaoke
1. Spawn `honya-translator-1..N` with disjoint `LineFieldScope`s and `typesetter-1..N` (plus optional `karaoke-kfx`) with disjoint `SignBlockScope`s.
2. Workers with disjoint scopes write at the same time. A write that hits a newer revision runs once more when the worker's own fields of those Lines still read as before; otherwise the worker reads the Lines again. Each worker's edits stay a review change of their own, with their own Keep and Undo.
3. Any cross-scope write attempt is rejected immediately by `SwarmScope` enforcement; never widen a worker's lease to work around a conflict — route the request via `@mention` to the owning worker instead.

### Stage 3 — TLC & Visual Burned-Clip QA
1. Once all `honya-translator-*` shards report done, retire them (`swarm_kill`) so `tlc-editor` can claim the full dialogue `LineFieldScope` without overlap.
2. Wake `qc-verifier` (`ReadOnly`) once TLC and typesetting/karaoke land:
   - Static signs: inspect composited `video_frame` (`subtitles: true`) and post:
     `Screenshot: hikari://clips/<id> | @04:12.400 L142 Shop sign perspective verified`
   - Moving signs, karaoke, or dense dialogue scenes: call `media_burn_clip` (`renderer: "active"`, `startMs..endMs` ≤ 60 s) and post:
     `Clip: hikari://clips/<id> | @04:10.000 L142 Moving train sign burned (libass)`
   - **Multimodal routing:** On `gpt-6.3-astra` (`video_read` `execution: "client"`) or Gemini 2.5/3.x/4.x, inspect the burned clip and audio natively; on image-only models (Claude), review the automatic timestamped PNG filmstrip + `audio_peaks` summary.
3. If the user or `qc-verifier` requests a fix (`SetQaStatus::fix_requested` or `@typesetter-1` on `#qa`), ONLY the owning worker wakes, commits a minimal fix, and posts an updated artifact for approval.

### Stage 4 — Font Audit & MKV Mux
1. Confirm via `swarm_status`: (a) all `qaTimeline` entries are `approved`, (b) `@qc-verifier` posted that the controlled-term audit is clean, and (c) `problems_list` has zero blocking errors.
2. If a standalone workspace font directory is requested, `@coordinator` runs `fonts_collect` (respecting `fsType` flags). Wake `muxer` (`MuxOutputScope`) to run read-only `fonts_audit`, `fonts_check_coverage`, and `mux_plan` (plus `mux_cut` / `mux_run` on granted outputs once user-approved).
3. Update all `plan.json` groups to `done`, summarize per-worker `AiReview` counts and mux verification on `#general`, and conclude with `[done]`.

## Stall Recovery & Emergency Controls

- **Zero-cost idle:** Workers waiting for review stay in `waiting` state and cost zero tokens.
- **Live model failover:** If a worker hits rate limits or needs stronger visual reasoning, pause or wait until `waiting`, call `swarm_model({ target, model, reason })`, and resume with its full history intact.
- **Emergency Stop All:** Halts every active worker turn and cancels running MCP Tasks (`mkvmerge`/`ffmpeg`) cleanly without leaving partial output files behind.
