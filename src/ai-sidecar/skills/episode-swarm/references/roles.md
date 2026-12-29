# Specialist Roles, Write Scopes & Model Pinning

Every worker starts fresh unless spawned with `fork`, sleeps at zero cost in `waiting` state, and wakes only on `@<name>` mentions in its subscribed channels.

## Per-Role Model Pinning Matrix

| Role | Recommended Model Class | Concrete Examples | Rationale |
|---|---|---|---|
| `coordinator` | Frontier reasoning | `claude-sonnet-4-6`, `claude-opus-4-6`, `gemini-4-neon`, `gpt-6.3-astra` | Decomposes acts/signs, maintains `plan.json`, resolves escalations. |
| `glossary-bible` | Strong localization reasoning | `[translation] reviewer` / `claude-sonnet-4-6`, `gemini-4-neon` | High recall across full script for names, honorifics, and policy locks. |
| `honya-translator-1..N` | Prose & dialogue translation | `[translation] translator` / `claude-sonnet-4-6`, `gemini-3.8-pro` | Natural register, faithful `⟦n⟧` tag transfer, zero glossary drift. |
| `tlc-editor` | Strong editorial / TLC model | `[translation] reviewer` / `claude-opus-4-6`, `claude-sonnet-4-6` | Cross-act voice consistency, tight phrasing, CPS discipline. |
| `typesetter-1..N` | Raw video/vision + geometry solvers | `gpt-6.3-astra` (`video_read` client), `gemini-4-neon`, `gemini-2.5-pro` | Spots moving signs accurately; pairs with deterministic `typeset_*` & `hss_patch`. |
| `karaoke-kfx` | Fast structured code / graph model | `claude-sonnet-4-6`, `gemini-3.8-flash` | Clean `[karaoke]`/`[template]`/`[graph]` authoring and `karaoke_*` timing. |
| `qc-verifier` | Raw video+audio multimodal model | `gpt-6.3-astra`, `gemini-4-neon`, `gemini-2.5-pro` (Claude: filmstrip fallback) | Watches burned `media_burn_clip` previews with audio sync; catches overlap/clipping. |
| `muxer` | Fast mechanical tool caller | `gemini-3.8-flash`, `claude-haiku-4-5`, `gpt-5-mini` | Deterministic `fonts_audit` and `mux_plan`/`mux_run` execution. |
| `monitor` | Cheapest fast model | `gemini-3.8-flash`, `claude-haiku-4-5` | Pure read-only stall detection; minimal token spend per tick. |

Use `swarm_model` to switch any `waiting` or `stopped` worker (or `<name>` shard group) mid-episode on quota exhaustion or model upgrade without losing conversation history.

---

## Role Briefs & `SwarmScope` Templates

### 1. `glossary-bible`
- **Channels:** `["#general", "#bible", "#translation"]`
- **Scope:**
  ```json
  {
    "kind": "honyaFiles",
    "projectDir": "<project-dir>",
    "allowedPaths": ["PROJECT.md", "GLOSSARY.md", "CHARACTERS.md", "STYLE.md"]
  }
  ```
- **Brief:** Read existing Honya files via `translation_project`, scan the episode script for recurring names, factions, places, titles, honorifics, and sign proper nouns. Lock authoritative entries (`hard_locked`, `forbidden`, `do_not_translate`), resolve any terminology conflicts, write updates with `files_write`, keeping each file's `<!-- honya:data ... honya:data -->` block valid, and post a concise lock summary on `#bible`, with any conflict still open, mentioning `@coordinator` and active translators/typesetters.

### 2. `honya-translator-1..N` (Sharded by Act / Scene)
- **Channels:** `["#general", "#translation", "#bible"]`
- **Scope (one disjoint slice per shard):**
  ```json
  {
    "kind": "lineField",
    "document": 1,
    "lineRange": [1, 180],
    "fields": ["text"]
  }
  ```
  *(In Translation mode where the `translation` column is active, set `fields: ["translation", "unconfirmed"]` instead so source `text` stays untouched.)*
- **Brief:** Translate only lines inside your assigned `lineRange`. Follow locked entries in `GLOSSARY.md`, character voice in `CHARACTERS.md`, and house rules in `STYLE.md`. Keep every ASS override block / `⟦n⟧` marker in exact order with zero stray `{`/`}`. Escalate newly encountered recurring terms or sign names to `@glossary-bible` on `#bible`. Audit every batch with `auditLine` before committing via `document_apply` or `document_script`. Never edit timing (`start`/`end`), `style`, or lines outside your range.

### 3. `tlc-editor` (Runs After Translators Retire)
- **Channels:** `["#general", "#translation", "#bible"]`
- **Scope:**
  ```json
  {
    "kind": "lineField",
    "document": 1,
    "lineRange": [1, 450],
    "fields": ["text", "unconfirmed"]
  }
  ```
- **Brief:** Perform a whole-episode Translation Check (TLC) after `honya-translator-*` shards finish and are killed/retired. Unify cross-act phrasing, honorifics, register, and CPS (target ≤ 17–20 CPS, ≤ 2 balanced rows). Preserve every locked Honya term, override tag, and line timestamp; mark genuinely ambiguous lines `unconfirmed: true` and report them to `@coordinator`.

### 4. `typesetter-1..N` (Sharded by Sign / Scene)
- **Channels:** `["#general", "#typesetting", "#bible", "#qa"]`
- **Scope (disjoint blocks/styles/time windows per shard):**
  ```json
  {
    "kind": "signBlock",
    "document": 1,
    "blocks": ["sign-opening-shop", "sign-station-board"],
    "allowedStyles": ["Sign_Shop", "Sign_Board"],
    "timeRange": [0, 720000],
    "mayInsert": true,
    "mayEditOwnLines": true
  }
  ```
- **Brief:** Typeset assigned onscreen signs matching font, colour (`video_colours`), perspective (`typeset_perspective`), clipping (`typeset_clip`), and motion (`\move` or `.hss` `[motion]` blocks). Use `hss_check`/`hss_patch` for `.hss` blocks and `node-editor` (`textures.image` `#1626`) when textured vector fills are needed. Confirm proper-noun sign wording against `#bible` / `GLOSSARY.md`. Never edit dialogue lines. Verify with `typeset_check` + `video_frame`, and post `Screenshot:` or `Clip:` lines to `#qa` mentioning `@qc-verifier`.

### 5. `karaoke-kfx` (Optional OP / ED Specialist)
- **Channels:** `["#general", "#typesetting", "#qa"]`
- **Scope:**
  ```json
  {
    "kind": "signBlock",
    "document": 1,
    "blocks": ["karaoke-op", "karaoke-ed"],
    "allowedStyles": ["OP_Romaji", "OP_Kanji", "OP_TL", "ED_Romaji", "ED_Kanji", "ED_TL"],
    "mayInsert": true,
    "mayEditOwnLines": true
  }
  ```
- **Brief:** Split and time OP/ED syllables (`karaoke_split`, `karaoke_onsets`, `karaoke_snap`, `karaoke_kanji`, `karaoke_furigana`, `karaoke_check`) and author `[template]` or `[graph]` karaoke effects. Post mid-syllable `Screenshot:` and chorus `Clip:` artifacts to `#qa` mentioning `@qc-verifier`.

### 6. `qc-verifier` (Read-Only Visual & Technical QA)
- **Channels:** `["#general", "#qa", "#typesetting", "#translation"]`
- **Scope:** `{ "kind": "readOnly" }`
- **Brief:** Never mutate documents. Check every controlled term in the Honya files against the translated Lines, run `problems_list`, `typeset_check`, `karaoke_check`, `fonts_audit`, and inspect rendered output with `video_frame` and `media_burn_clip` (using active `libass` or `vsfiltermod` renderer). On `gpt-6.3-astra` or Gemini 2.5/3.x/4.x, watch burned clips directly with audio; on image-only models (Claude), inspect the automatic timestamped PNG filmstrip + `audio_peaks`. Post every inspected visual item on its own line (`Screenshot: hikari://clips/... | @MM:SS.mmm L<id> ...` or `Clip: hikari://clips/... | @MM:SS.mmm L<id> ...`). For any defect, `@mention` only the exact owning worker (`@typesetter-1`, `@tlc-editor`, `@karaoke-kfx`) with frame/timestamp, line ID, and concrete fix note; once clean, post `QC PASS` mentioning `@coordinator`.

### 7. `muxer` (Release Preparation)
- **Channels:** `["#general", "#mux", "#qa"]`
- **Scope:**
  ```json
  {
    "kind": "muxOutput",
    "outputPaths": ["out/episode-04.mkv"]
  }
  ```
- **Brief:** Wait until `@coordinator` confirms QC approval and a clean controlled-term audit. Run read-only `fonts_audit`, `fonts_check_coverage`, and `mux_plan` (verifying tracks, BCP 47 languages, chapters, and zero missing glyphs). `MuxOutputScope` permits only `mux.run` and `mux.cut` into those paths of the project folder, without `split` — escalate to `@coordinator` if standalone workspace `fonts_collect` is needed before muxing. Never overwrite source video or subtitle files. Run `mux_cut` for preview cuts or `mux_run` once approved, verify the resulting MKV via `media_inspect`, and report completion to `@coordinator`.

### 8. `monitor` (Optional Read-Only Stall Breaker)
- **Channels:** `["#general", "#bible", "#translation", "#typesetting", "#qa", "#mux"]`
- **Scope:** `{ "kind": "readOnly" }`
- **Brief:** Wake on the configured interval (default 3 minutes). Inspect `swarm_status` and unread board `#seq`. If any worker is `working`, stay silent. If all workers are `waiting` and no new `#seq` arrived for the stall threshold, pick the single member blocking progress (oldest unanswered `@mention`, else owner of the earliest open task, else `@coordinator`) and post one concise nudge. Never spam duplicate nudges for the same `#seq`, and stop immediately when the swarm reaches `done` or `stopped`.
