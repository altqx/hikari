# HikariSub AI Harness, MCP Server, Multimodal Video & Honya/Typesetting Swarm

Researched 2026-12-25 against `altqx/hikari` `origin/main` at `195753e475` (`v0.1.0-beta.9` branch line, including `hikari-accounts`, `textures.image` `#1626`, `hikari-vsfiltermod`, and `hikari-matroska` muxing), local Antigravity `$swarm` reference specifications, and primary vendor specifications/documentation fetched on 2026-12-25.

How to read this document:
- Every factual claim about HikariSub cites an exact repository `file:line`.
- Every external claim cites the owning primary specification or vendor documentation (MCP 2026-07-28, SEP-2640 `io.modelcontextprotocol/skills`, Agent Skills `agentskills.io`, OpenAI `gpt-6.3-astra` Responses API, Google Gemini API, Anthropic Messages API, OpenRouter API, Cloudflare Code Mode, FFmpeg filter documentation, and Antigravity `$swarm` skills).
- Lines marked *inference* or *recommendation* are architectural conclusions derived from those verified facts. Where a vendor page did not state a limit or capability, this note explicitly says so.

---

## Pinned Sources

- **HikariSub workspace:** `altqx/hikari` `origin/main` at `195753e475` (2026-12-25).
- **Prior HikariSub research & docs:** [`hikari-ai-integration.md`](hikari-ai-integration.md), [`agent-sdk-hosting.md`](agent-sdk-hosting.md), [`ai-sidecar-runtime.md`](ai-sidecar-runtime.md), [`ai-sidecar-sandbox.md`](ai-sidecar-sandbox.md), [`ai-web-search-and-tool-search.md`](ai-web-search-and-tool-search.md), [`hss-format.md`](hss-format.md), [`mkv-muxing.md`](mkv-muxing.md), [`multi-agent-orchestration.md`](multi-agent-orchestration.md), [`docs/ai-translation.md`](../ai-translation.md).
- **Local Antigravity `$swarm` reference specs:** `builtin/skills/swarm_pane/SKILL.md` (`plan.json` Overview + `Screenshot:` timeline protocol) and `builtin/skills/swarm_monitor/SKILL.md` (board `#seq` stall detection, `@mention` wakeup, channels, dormant/resume lifecycle).
- **External primary specs & docs (fetched 2026-12-25):**
  - Model Context Protocol `2026-07-28` (`modelcontextprotocol.io/specification/2026-07-28`), `io.modelcontextprotocol/tasks`, and `io.modelcontextprotocol/skills` (SEP-2640, `github.com/modelcontextprotocol/ext-skills`).
  - Agent Skills open standard (`agentskills.io`).
  - OpenAI Responses API & `gpt-6.3-astra` documentation (`developers.openai.com`, `openai.com`): `video_read` (`execution: "server" | "client"`), `input_video_reference`, `input_audio`, pricing & limits.
  - Google Gemini API documentation (`ai.google.dev`, `aistudio.google.com`): Gemini 4 / 3.8 / 2.5 video & audio understanding, `videoMetadata` (`startOffset`, `endOffset`, `fps`), `mediaResolution`, File API (2 GB) vs inline (<20 MB), 32 tokens/sec audio rate.
  - Anthropic Developer Platform (`platform.claude.com`): Programmatic Tool Calling (`allowed_callers`), Tool Search (`defer_loading` / `tool_reference`), and current image/document vs audio/video input status.
  - OpenRouter API documentation (`openrouter.ai/docs`): `input_modalities=video|audio`, `input_audio`, `input_video`.
  - Cloudflare Code Mode (`blog.cloudflare.com`): `search()` + `execute()` server-side and client-side TypeScript isolate pattern.
  - FFmpeg filter documentation (`ffmpeg.org/ffmpeg-filters.html`): `ass` and `subtitles` filters (`filename`, `fontsdir`, `original_size`, `alpha`).

---

## 0. Executive Summary & Gap Matrix

HikariSub already has an unusually strong foundation: a 131-operation typed host API (`HA1`), an OS-sandboxed Bun TypeScript sidecar with zero direct sockets (`src/ai/src/http_relay.rs`), an MCP 2026-07-28 stateless server (`src/ai-sidecar/src/mcp/server.ts`), a complete `mkvmerge` muxing engine (`src/matroska/src/mux/`), dual subtitle renderers (`src/libass/`, `src/vsfiltermod/`), a node-effects engine with image textures (`#1626`, `src/node-effects/src/textures.rs`), Honya's deterministic translation pipeline (`src/ai-sidecar/src/translate/`), and a staged per-line Keep/Undo review system (`src/ai/src/ai_review.rs`).

Yet six concrete architectural gaps stop both HikariSub's built-in AI and external connected agents (Claude Code, Codex, Cursor, Antigravity, Zed) from doing **everything** in the app reliably, safely, and fast:

| Pillar | What Exists Today (Verified) | Concrete Gap | Target Best-in-Class Architecture |
|---|---|---|---|
| **1. MCP Server & Harness** | MCP `2026-07-28` + legacy `initialize` (`mcp/server.ts:8-9`); `readOnlyHint` only (`catalogue.ts:232`); `tools/list` dumps all 95+ tools (`server.ts:239`). | Context bloat (~12k–16k tokens up front to external clients); no `outputSchema`/`structuredContent`, no `destructiveHint`/`idempotentHint`, no `prompts/*`, no async `io.modelcontextprotocol/tasks`, no `audio`/`resource_link` tool results. | Progressive tool disclosure (`core` + `search_tools` or `code-mode` profile), full MCP `2026-07-28` annotations + `outputSchema`, `io.modelcontextprotocol/tasks` for long jobs, `prompts/*`, and `audio` + `resource_link` clip returns. |
| **2. Video, Cut-and-Mux & Hardsub Burn-in** | `video.frame`, `video.ink_bounds`, `video.colours`, `video.keyframes`, `audio.peaks` (`operations.rs:146-156`); full `mkvmerge` engine + `--split parts:` (`matroska/src/mux/split.rs:5`); `libass` + `vsfiltermod`. | **Zero** HA1/MCP tools for MKV inspect/mux/cut, audio clip extraction, or hardsub burn-in; `ffmpeg` is only used in test fixtures (`media-protocol/tests/`). | Confined `media.inspect`, `media.extract_audio`, `mux.plan` / `mux.run` / `mux.cut` (`mkvmerge`), and `media.burn_clip` / `media.burn_video` (`ffmpeg` `ass=` + `fontsdir=` AND exact-parity piped `media-helper` + `VSFilterMod`/`libass`) via MCP Tasks. |
| **3. Fast Programmatic Editing** | `document_apply` (JSON patch ops, 1,069-token schema) and `automation_run` (unsandboxed LuaJIT, prompts user every single run: `automation_ops.rs:170`). | Bulk edits (retiming 500 lines, regex/tag rewrites, karaoke/HSS generation) either burn dozens of huge JSON tool calls or trip manual Lua approval every time. | Zero-IO, zero-network sandboxed **Code Mode** (`document_script`) running typed TS/JS against an in-memory Document/HSS AST snapshot with dry-run diff + atomic single-undo AI Review commit, plus structured `.hss` block patch with live compiler diagnostics. |
| **4. Raw Video & Audio Multimodal Models** | `Capabilities { tools, vision, video }` (`providers.rs:95-99`); `catalogue.ts:30` hardcodes `video: false`; `Part` has `text \| image` only (`types.ts:26-31`); HTTP relay passes request bodies as base64 in 16 MiB JSON-RPC (`http_relay.rs:560-570`). | Cannot send video clips or audio clips to `gpt-6.3-astra`, Gemini 4 / 3.8 / 2.5, or OpenRouter; cannot answer Astra's local `video_read` (`execution: "client"`) calls; cannot upload >12 MiB files without breaking IPC limits. | Add `audio` capability + real modality parsing; support `gpt-6.3-astra` `video_read` (`execution: "client"` served directly from `media-helper` + `libass`/`VSFilterMod` with **zero upload**!), `input_audio`, Gemini `inlineData`/File API + `videoMetadata { startOffset, endOffset, fps }` + `mediaResolution`, OpenRouter `input_video`/`input_audio`, `bodyFileHandle` streaming in `http_relay.rs`, and filmstrip fallback for Claude. |
| **5. `.hss` / App Knowledge & Skills on MCP** | 5 document resources (`hikari://documents[/{id}[/lines\|styles\|info]]`, `resources.ts:32-76`); 3 bundled skills (`karaoke-templater`, `translation`, `typesetting`, `bundled.ts:14-18`) stuffed into `read_skill`'s description. | No live resources for `.hss` syntax/blocks/compile diagnostics, node-effects catalogue (`#1626` `textures.image`), active media/selection/playhead, or commands; no SEP-2640 `io.modelcontextprotocol/skills`; missing skills for `.hss`, node-effects, mux/burn, code-edit, and episode swarm. | Rich `hikari://` live resource graph + SEP-2640 `io.modelcontextprotocol/skills` (`skills/list`, `skills/get`, `skill://` URIs with SHA-256 manifests) + 8 curated bundled skills automatically discovered by both built-in AI and external MCP clients. |
| **6. Honya & Typesetting `$swarm` Engine** | `agent_delegate` depth-1, max 4 children (`tasks.rs:6`), `outside_scope` rejects everything except `document.apply` (`tasks.rs:163`), whole-document `revision` collisions, single-thread child view. | Cannot coordinate parallel translators + typesetters + QC + muxer; sub-agents cannot call `typeset_*`/`effects_*`/`karaoke_*`; no shared `@mention` board, no sleeping zero-cost workers, no live model switching, no typed Swarm event/projection contract for the UI. | `$swarm`-structured engine (coordinator + `#seq` board + `@mention` wakeup + channels + sleeping workers + live `swarm.model` switch + optional `monitor`), disjoint `SwarmScope` with automatic non-overlapping patch rebasing, reusable `episode-swarm` skill over MCP, and a typed projection/command contract consumed by the redesigned GPUI Swarm UI (see [`ai-panel-and-threads-redesign.md`](ai-panel-and-threads-redesign.md)). |

---

## 1. Existing Codebase Audit (Primary Source)

### 1.1 Host API (`src/api/`) and Sidecar Tool Catalogue (`src/ai-sidecar/src/tools/`)

- **131 HA1 operations** and **26 `$defs`** are defined in `src/ai-sidecar/src/tools/api.json` and dispatched in `src/api/src/operations.rs:58-200`.
- **92 HA1 operations** are mapped into 9 tool groups in `src/ai-sidecar/src/tools/catalogue.ts:6-20,57-166`:
  - `core` (19 HA1 ops + `search_tools` + `search_commands` = 21 tools): `documents_*`, `lines_*`, `blocks_list`, `styles_list`, `info_list`, `selection_*`, `document_apply`, `video_info`, `video_frame_at_time`, `video_time_of_frame`, `audio_info`, `files_*`, `run_command`.
  - `typeset` (12): `video_frame`, `video_ink_bounds`, `video_colours`, `video_keyframes`, `video_set_keyframes`, `typeset_perspective`, `typeset_clip`, `typeset_drawing`, `typeset_shift`, `typeset_hydra`, `typeset_check`, `typeset_apply`.
  - `translate` (1): `translation_project` (read-only; `translation.project_write` is in `kUnoffered` at `catalogue.ts:175`).
  - `karaoke` (12): `audio_peaks`, `karaoke_syllables`, `karaoke_split`, `karaoke_time`, `karaoke_onsets`, `karaoke_snap`, `karaoke_kanji`, `karaoke_furigana`, `karaoke_check`, `karaoke_template_preview`, `karaoke_apply_template`, `karaoke_align`.
  - `automation` (2): `automation_run`, `automation_macros`.
  - `effects` (12): `nodes_catalogue`, `nodes_validate`, `effects_graphs`, `effects_graph`, `effects_edit`, `effects_preview`, `effects_save`, `effects_apply`, `generated_bake`, `generated_remove`, `generated_reroll`, `generated_update_rules`.
  - `plugins` (6), `git` (18), `app` (10: `problems_list`, `problems_fix`, `panels_*`, `settings_*`).
- **Plus sidecar-native tools:** `read_skill` (`src/ai-sidecar/src/skills/skills.ts:17-31`), `update_plan` (`src/ai-sidecar/src/agent/session.ts:41-66`), and 4 sub-agent tools (`agent_capabilities`, `agent_delegate`, `agent_task_status`, `agent_task_cancel` in `src/ai-sidecar/src/agent/tasks.ts:52-77`).
- **Key gaps in `src/api/`:**
  - `media_ops.rs` (`src/api/src/media_ops.rs:1-820`) handles single-frame BGRA capture (`video.frame`), ink bounds, pixel colour sampling, keyframes, and audio peaks — **no** stream/chapter/attachment listing, **no** audio clip extraction, **no** video cut/mux, and **no** subtitle burn-in.
  - `block_ops.rs` (`src/api/src/block_ops.rs:41-112`) is **read-only** (`blocks.list`). There is no structured `.hss` block write/patch or live `.hss` compile/diagnostic check operation (`hikari-hss-compile` is not wired into `src/api/`).
  - `automation_ops.rs:163-211` enforces `if !caller.script_approved` on every `automation.run`, because `src/lua-helper/` exposes full LuaJIT/FFI/DependencyControl (`docs/automation.md:11`: "is not a security sandbox"). There is no sandboxed, approval-free bulk scripting operation.

### 1.2 MCP Server & Resources (`src/ai/src/mcp_server.rs`, `src/ai/src/mcp_bridge.rs`, `src/ai-sidecar/src/mcp/`)

- **Transports & auth (`src/ai/src/mcp_server.rs:150-420`, `src/ai/src/mcp_bridge.rs:1-141`):** Rust owns all listeners (private Unix socket `0600` / Windows named pipe + loopback `127.0.0.1` Streamable HTTP with 32-byte CSPRNG bearer token in `ai/mcp.json` and constant-time comparison at `mcp_server.rs:108-117`). `hikarisub --mcp` bridges stdio to the running app. `MAX_MESSAGE_BYTES = 16 MiB` (`mcp_server.rs:23`).
- **Protocol (`src/ai-sidecar/src/mcp/server.ts:8-246`):** Speaks MCP `2026-07-28` (`_meta["io.modelcontextprotocol/protocolVersion"]`, `Mcp-Method`, `Mcp-Name`, `server/discover`) AND legacy `initialize` (`2025-11-25` back to `2024-11-05`).
- **Concrete gaps in `mcp/server.ts` and `mcp/resources.ts`:**
  1. **`tools/list` dumps every tool (`mcp/server.ts:239`):** `state.tools.list(true)` returns all 92+ HA1 tools plus `search_tools`, `search_commands`, and `read_skill` (~95+ tools). While HikariSub's own `AgentSession` enforces a 5,000-token up-front budget (`docs/research/ai-web-search-and-tool-search.md:31`, `toolset.ts:138`), external MCP clients (Claude Code, Codex, Cursor, Antigravity, Zed) get blasted with the entire catalogue up front.
  2. **Minimal annotations & no `outputSchema` (`catalogue.ts:231-233`):** `tool()` sets only `annotations: { readOnlyHint: access === "read" }` — omitting `destructiveHint`, `idempotentHint`, `openWorldHint`, `title`, and `outputSchema` / `structuredContent`.
  3. **No `prompts/list`, `prompts/get`, `skills/list`, `skills/get`, or `tasks/*` (`mcp/server.ts:229-260`):** Any call to these methods returns `Method not found`.
  4. **Sparse resources (`mcp/resources.ts:27-105`):** Only 5 URIs exist: `hikari://documents`, `hikari://documents/{id}`, `/lines`, `/styles`, `/info`. Even `hikari://documents/{id}/lines` fetches up to 5,000 lines per page into a single giant JSON blob (`resources.ts:111-125`) with no range/filter template or `.hss` block view.
  5. **No media beyond PNG (`toolset.ts:10`, `mcp/client.ts:104-115`):** `Content` is `{ type: "text" } | { type: "image" }`; audio and video content blocks returned by external MCP servers are stripped to JSON text (`mcp/client.ts:110-111`), and HikariSub's server never returns MCP `audio` or `resource_link` blocks.

### 1.3 Providers, Sidecar Relay & Capabilities (`src/ai/src/providers.rs`, `src/ai/src/http_relay.rs`, `src/ai-sidecar/src/providers/`)

- **SDK versions already in `src/ai-sidecar/package.json:11-17`:** `openai: 7.74.0`, `@google/genai: 3.9.0`, `@anthropic-ai/sdk: 1.20.0`, `@anthropic-ai/claude-agent-sdk: 0.3.346`, `@modelcontextprotocol/sdk: 1.32.2`, Bun `1.4.5`, TypeScript `6.0.3`.
- **Modality blindness:**
  - `src/ai/src/providers.rs:95-99` defines `Capabilities { tools, vision, video }` — **no `audio: bool`**.
  - `src/ai/src/providers.rs:460-500` sets `video: true` only for `Preset::Gemini` (`:495`), and `video: false` for `Preset::OpenAI` (`:477`) and `Preset::OpenRouter` (`:468`).
  - `src/ai-sidecar/src/providers/catalogue.ts:26-31` inspects OpenRouter's `architecture.input_modalities` for `"image"`, then **hardcodes `video: false`** (`:30`) and ignores `"audio"` and `"video"`!
  - `src/ai-sidecar/src/providers/types.ts:26-31` defines `Part` as `text | image | ToolCall | toolResult | ProviderState` — no `video`, `audio`, or `videoReference` part.
  - `openai.ts` (`:69-81`, `:186-195`), `gemini.ts` (`:43-50`), and `anthropic.ts` (`:78-84`) serialize only `text` and `image` parts.
- **IPC body bottleneck (`src/ai/src/http_relay.rs:560-570`):** Request bodies travel from the sidecar to Rust as a single base64 string inside JSON-RPC (`_hikari/http.request`), bounded by the 16 MiB IPC ceiling. That blocks uploading >12 MiB clips to OpenAI's Files API or Gemini's File API without adding a host-streamed file handle.

### 1.4 Media, Muxing, Rendering, `.hss` & Node Effects (`src/matroska/`, `src/hss*`, `src/libass/`, `src/vsfiltermod/`, `src/media-helper/`, `src/node-effects/`)

- **`src/matroska/src/mux/`** is production-ready and surprisingly complete:
  - `find.rs` locates bundled or system `mkvmerge`/`mkvextract`/`mkvpropedit` (`>= v54.0`, `mod.rs:40`).
  - `identify.rs` parses `mkvmerge -J` (tracks, BCP 47 + legacy languages, all 8 Matroska flags, attachments, chapters).
  - `split.rs:2-29` already validates all 7 `mkvmerge --split` modes including `parts:00:01:30-00:20:00` and `parts-frames:1-28800` and single-file joins (`+`).
  - `runner.rs:102-160` stages output to `<name>.partial.mkv`, enforces `refuse_subtitles_as_output` and `refuse_input_as_output`, parses `#GUI#progress N%`, supports `AtomicBool` cancellation, verifies the muxed file against the plan (`check.rs`), and atomically renames into place.
- **`src/hss-mux/`** reads/writes `.hss` `mux`, `chapter`, and `edition` blocks.
- **`src/libass/`** and **`src/vsfiltermod/`** both implement `hikari_seams::SubtitleRenderer` (`src/vsfiltermod/src/lib.rs:133-180` loads the `altqx` VSFilterMod CSRI fork dynamically and renders directly into a BGRA surface with memory fonts).
- **`src/media-helper/`** (`helper.rs:1-160`) already decodes frame-accurate video and seamless resampled PCM audio (`PcmSession`) via FFMS2 in an isolated helper process.
- **`ffmpeg`** is currently invoked only inside test suites (`src/media-protocol/tests/media_fixtures/mod.rs:81`, `src/audio-core/tests/helper_audio.rs:47`), not as a runtime tool discovery/runner service.
- **`src/node-effects/`** includes recent `beta.9` **`textures.image`** (`#1626`, `src/node-effects/src/textures.rs:124-130`, `src/node-effects/src/image_source.rs:75-300`, `src/node-effects/src/catalogue.rs:2382`), which loads relative image paths confined to the document/project folder with `<relative-path> <sha256>` digests in `.hss`. None of the bundled skills document `textures.image` or `.hss` blocks yet.

### 1.5 Honya Translation & Multi-Agent Runtime (`src/ai-sidecar/src/translate/`, `src/ai/src/tasks.rs`, `src/ai-ui/`)

- **Honya pipeline (`src/ai-sidecar/src/translate/pipeline.ts:127-250`, `honya.ts:1-221`, `audit.ts:1-53`):**
  - Already implements chunking (1,000-token budget, 5 s scene-gap splits), pre-pass discovery, scoped glossary/character injection (`kMaxTerms = 80`, `kMaxCharacters = 40`), deterministic `auditLine` (preserving `⟦n⟧` tag markers, rejecting `{ }`, enforcing `hard_locked` / `forbidden` / `do_not_translate`), reviewer retries (up to 3), approved-only glossary/character discovery persistence (`GLOSSARY.md`, `CHARACTERS.md`, `STYLE.md`, `PROJECT.md`), and whole-run coherence sweeps.
  - **Limitation:** Runs strictly **serially**, chunk-by-chunk (`pipeline.ts:141-145`), only via the inline Translate action (`docs/ai-translation.md:3`), with no visual/audio scene context, no parallel act/scene sharding, and no coordination with typesetting or visual QC.
- **Current sub-agents (`src/ai/src/tasks.rs:6-180`, `src/ai-sidecar/src/agent/tasks.ts:52-150`, `src/ai-ui/src/agent_panel/sub_agent.rs:1-101`):**
  - Hard-capped at `MAX_RUNNING_CHILDREN = 4` (`tasks.rs:6`), depth 1, disjoint `TaskScope { document, lines }`.
  - **`outside_scope` (`tasks.rs:154-179`) blocks EVERY write operation except `document.apply`!** A sub-agent cannot run `typeset_apply`, `effects_save`, `effects_apply`, `karaoke_apply_template`, `files_write`, or `mux_*`.
  - Whole-document `revision` checking (`docs/api.md:45`) means parallel sub-agents working on disjoint lines still trigger `stale_revision` errors on each other's writes.
  - Sub-agent UI (`src/ai-ui/src/agent_panel/sub_agent.rs:50-100`) is a read-only child thread view inside the single `AgentPanelView` — no Overview board, no shared `@mention` feed, no live model switcher, and no Visual QA Timeline.

---

## 2. Best-in-Class MCP Server & Harness Architecture

### 2.1 Primary-Source MCP `2026-07-28` Capabilities

Per the official MCP `2026-07-28` specification (`modelcontextprotocol.io/specification/2026-07-28`) and official extensions:

1. **Stateless Core + Cacheable Lists:** Requests carry `io.modelcontextprotocol/protocolVersion` and `io.modelcontextprotocol/clientCapabilities` in `_meta`, with `Mcp-Method` and `Mcp-Name` HTTP headers for routing/auth. `tools/list` is explicitly cacheable.
2. **Tool Schemas & Annotations:**
   - `inputSchema` (JSON Schema 2020-12) AND optional **`outputSchema`** paired with **`structuredContent`** in `CallToolResult`, letting hosts and programmatic callers validate structured JSON outputs without fragile text parsing.
   - Complete **`annotations`**: `readOnlyHint`, `destructiveHint`, `idempotentHint`, `openWorldHint`, plus human-readable `title`. (Per spec, clients treat annotations as hints unless from a trusted server; HikariSub's own `src/ai/src/policy.rs:88-100` already enforces this on incoming MCP servers.)
3. **Tasks Extension (`io.modelcontextprotocol/tasks`):** Graduated to a formal versioned extension in `2026-07-28`. Long-running tool calls return a durable `taskId` instead of blocking HTTP/stdio until timeout, with poll/update/cancel lifecycle (`tasks/get`, `tasks/update`, `tasks/cancel`). Ideal for HikariSub's muxing, burn-in, forced alignment, Honya translation, and Swarm orchestration.
4. **Skills Extension (`io.modelcontextprotocol/skills`, SEP-2640):** `skills/list` and `skills/get` return skill frontmatter + file manifests with byte sizes and **SHA-256 digests**; files are read on demand through standard `resources/read` with `skill://<name>/<path>` URIs (see §6).
5. **Multimodal Content Blocks:** `CallToolResult.content` natively supports `text`, `image`, **`audio`** (`{ type: "audio", data, mimeType, annotations? }`), and **`resource_link`** / embedded resources (avoiding base64-blasting multi-megabyte video clips inline over JSON-RPC).
6. **Prompts (`prompts/list`, `prompts/get`):** Standardizes slash-command workflows in Claude Code, Cursor, Zed, and Antigravity (e.g., `/hikari:typeset-sign`, `/hikari:qc-scene`, `/hikari:honya-episode`, `/hikari:cut-preview`).

### 2.2 Solving External MCP Context Bloat (Progressive Disclosure + Profiles)

Every top harness converges on keeping the initial tool surface small:
- **VS Code Copilot** enforces a hard 128-tool cap and uses virtual tool groups (`hikari-ai-integration.md:145`).
- **Anthropic** documents tool-selection degradation past 30–50 tools and uses `defer_loading` + `tool_reference` (`ai-web-search-and-tool-search.md:107-110`).
- **Cloudflare's Code Mode MCP server** compresses 2,500+ API endpoints into **2 tools (`search` + `execute`)**, cutting initial tool tokens by **99.9%** (~1.17M → ~1k tokens) (`blog.cloudflare.com`).

**HikariSub today has a glaring asymmetry:** its internal `AgentSession` enforces a 5,000-token core budget (21 tools up front + `search_tools`), whereas its external MCP server (`src/ai-sidecar/src/mcp/server.ts:239`) calls `state.tools.list(true)` and dumps **all ~95 tools** (~13k–16k tokens) into every connected Claude Code / Codex / Cursor / Zed / Antigravity session!

**Recommended MCP Tool Surface Design:**
1. **Default `"progressive"` profile (20–24 crisp tools up front, ≤ 4,500 tokens):**
   - Core document & selection reads/writes (`documents_list`, `documents_get`, `lines_list`, `lines_get`, `lines_find`, `blocks_list`, `styles_list`, `info_list`, `selection_get`, `selection_set`, `document_apply`),
   - **Code Mode tool (`document_script`)** + structured **`.hss` patch (`hss_patch`)** (see §4),
   - Essential media inspection (`video_info`, `audio_info`, `video_frame`),
   - Discovery & orchestration (`search_tools`, `search_commands`, `run_command`, `read_skill`),
   - Files (`files_list`, `files_read`, `files_write`).
   - All specialized domain groups (`typeset`, `karaoke`, `effects`, `mux`, `video_edit`, `translate`, `swarm`, `git`, `plugins`, `app`) load dynamically via `search_tools`.
2. **Optional query/header/CLI profile selector:**
   - `?profile=progressive` (default), `?profile=code-mode` (minimal ~8 tools: `search_tools`, `document_script`, `hss_patch`, `media_inspect`, `video_frame`, `media_burn_clip`, `mux_run`, `read_skill`), or `?profile=full` (for legacy clients that refuse dynamic tool loading), plus `?groups=core,typeset,mux` for stateless MCP `2026-07-28` clients.
   - For legacy stateful MCP clients (`initialize`), emit `notifications/tools/list_changed` when `search_tools` expands a connection's offered set (flipping `listChanged: true` in `server.ts:216`).
   - For stateless MCP `2026-07-28` clients, `tools/call` ALWAYS accepts any valid tool in the catalogue (which `server.ts:245` already allows via `state.tools.has(name)`!), while `search_tools` returns the exact JSON schemas inline in its `structuredContent` so the model can call them immediately without needing server-side session state.
3. **Full `annotations` + `outputSchema` generated automatically from `api.json`:**
   - Extend `src/api/data/reference-v1.json` and `src/ai-sidecar/tools/gen-api.ts` so every HA1 operation declares `readOnly`, `destructive`, `idempotent`, `openWorld`, and a result JSON Schema emitted as MCP `outputSchema` + `structuredContent`.
4. **Rich `instructions` field (`server.ts:19-21`):**
   - Upgrade the 3-line `kInstructions` string into a concise (~250-token) authoritative operating guide covering: `hikari://` resources, `document_script` for bulk edits (>5 lines), `hss_patch` for `.hss` blocks, `video_frame` / `media_burn_clip` for visual QA, `search_tools` groups, and SEP-2640 `skills/list`.

---

## 3. Full Video, Cut-and-Mux, and Hardsub Burn-in Pipeline for AI

### 3.1 End-to-End Capabilities Required

To inspect, cut, mux, QA, and deliver anime/video episodes without leaving HikariSub (or shelling out unsafely), both built-in AI and external MCP clients need six atomic, confined operations:

| Operation (HA1 / MCP) | Backing Engine | Sync / Async | Purpose |
|---|---|---|---|
| `media.inspect` | `mkvmerge -J` (`src/matroska/src/mux/identify.rs`) + `media-helper` FFMS2 fallback (`src/media-helper/`) | Sync | Full container inventory: video/audio/subtitle tracks (codecs, BCP 47 language, flags, resolution, FPS, CFR/VFR timecodes, duration), chapters/editions, font attachments, and keyframe summary. |
| `media.extract_audio` | `media-helper` `PcmSession` (`src/media-helper/src/helper.rs:64`) → WAV/FLAC/MP3/Opus (via bundled/detected `ffmpeg` or pure-Rust WAV writer) | Sync (<60 s) / Task | Extract a time range (`startMs..endMs`, specific `audioTrack`) as WAV/MP3/Opus for native audio models (`gpt-6.3-astra`, Gemini), timing/karaoke verification, or MCP `type: "audio"` return. |
| `mux.plan` | `src/matroska/src/mux/` + `src/hss-mux/` + `src/fonts/` (font collector) | Sync | Dry-run a full or partial MKV mux plan: auto-collect & subset fonts from the active `.ass`/`.hss`, verify missing glyphs (`fsType`, glyph coverage), check track flags/languages/chapters, and return exact `mkvmerge` plan + warnings without writing files. |
| `mux.cut` / `mux.run` | `src/matroska/src/mux/runner.rs` (`mkvmerge --gui-mode`) | Async MCP Task (`io.modelcontextprotocol/tasks`) | Execute a full mux OR a **fast lossless cut-and-mux** (`range: { startMs, endMs }` → `mkvmerge --split parts:<start>-<end>` per `split.rs:5`) combining selected video/audio tracks, compiled `.hss`→`.ass` (or `.ass`), chapters, and collected fonts into a verified MKV. |
| `media.burn_clip` | **Path A (libass):** `ffmpeg` `-ss`/`-to` + `ass=filename=...:fontsdir=...`<br>**Path B (exact parity / VSFilterMod):** `media-helper` (FFMS2) + `libass` / `VsFilterModRenderer::render_into` piped as `rawvideo bgra` + audio slice into `ffmpeg` | Async MCP Task (fast: 2–6 s for a 10 s 720p clip) | Cut a frame-exact time range (`startMs..endMs`, e.g., 5–20 s), burn subtitles (active document, single line, or subset) using the **active renderer (`libass` or `vsfiltermod`)**, and output a compact MP4/WebM clip (`720p`/`1080p`, H.264/AAC) stored in HikariSub's private scratch dir with a `hikari://clips/<id>` handle for multimodal video AI QA or GPUI Swarm Timeline playback. |
| `media.burn_video` | Same as `media.burn_clip` (full duration, configurable CRF/preset/codec/hardware encoder) | Async MCP Task (progress % + cancel) | Full-episode hardsub export with explicit user approval/confirmation and progress reporting. |

### 3.2 Renderer Parity: Why Piped `media-helper` + `VSFilterMod`/`libass` Matters

FFmpeg's built-in `ass` and `subtitles` filters (`ffmpeg.org/ffmpeg-filters.html`) link **system/FFmpeg's `libass`**, which has two major caveats for HikariSub:
1. **VSFilterMod incompatibility:** FFmpeg's `ass` filter cannot render VSFilterMod-specific tags (`\1img`–`\4img`, `\fsvp`, `\frs`, `\jitter`, `\mover`, `\moves3`, `\distort`, `\z`). HikariSub already ships `hikari-vsfiltermod` (`src/vsfiltermod/src/lib.rs:133-180`), which renders directly onto BGRA buffers using the `altqx` VSFilterMod CSRI fork.
2. **Fork parity:** HikariSub pins `altqx/libass` (`partial-redraw-and-playback-perf.md:3`), whose font matching and layout can differ subtly from whatever `libass` version the user's system `ffmpeg` was linked against.

**Recommended dual-backend burn-in design:**
- **Fast path (`renderer: "ffmpeg-libass"`, optional):** Compiles `.hss`→`.ass` and collects fonts into a clean ASCII temp directory (`<scratch>/burn-<id>/sub.ass` and `<scratch>/burn-<id>/fonts/`) so the FFmpeg filter argument is strictly `ass=filename=sub.ass:fontsdir=fonts` with `current_dir(<scratch>/burn-<id>)` — completely eliminating FFmpeg filtergraph escaping bugs (`:`, `\`, `'`, `[`, `]`, Windows drive letters `C:\`) and filter-injection attacks!
- **Exact-parity path (`renderer: "hikari-libass" | "vsfiltermod"`, default for `media.burn_clip` QA previews):** Decodes frames `[startMs..endMs]` via `hikari-media-helper` (FFMS2), composites each frame in-process via HikariSub's own `LibassRenderer` or `VsFilterModRenderer` (using the exact memory fonts and active script!), and pipes raw BGRA frames (`-f rawvideo -pix_fmt bgra -s WxH -r fps -i pipe:0`) alongside the trimmed audio stream (`-ss ... -to ... -i <video>`) into `ffmpeg` for H.264/MP4 or VP9/WebM encoding. For a 10 s 720p24 QA clip (240 frames), piping ~880 MB over an OS pipe to `x264 -preset veryfast` takes ~2–4 seconds on a modern CPU and guarantees **100% pixel parity** with HikariSub's viewport!

### 3.3 Cut-and-Mux: Copy vs. Re-encode Trade-offs

| Mode | Tool | Frame Accuracy | Speed (15 s clip) | Supports Hardsub? | Container |
|---|---|---|---|---|---|
| `copy` (lossless) | `mkvmerge --split parts:<start>-<end>` (`src/matroska/src/mux/split.rs:5`) | Keyframe-bounded (snaps to preceding IDR frame) | < 0.5 s | No (softsub + fonts + chapters) | `.mkv` |
| `reencode` (softsub or hardsub) | `ffmpeg` (or piped Hikari renderer + `ffmpeg`) | **Frame-exact** | ~2–5 s (720p) | **Yes** (`libass` or `vsfiltermod`) | `.mp4` / `.webm` / `.mkv` |

### 3.4 Security, Confinement & Discovery Invariants

- **Zero shell invocation:** Both `mkvmerge` and `ffmpeg` are invoked strictly via `std::process::Command::new(bin).args(...)` (no `sh -c` or `cmd /C`). Add a dedicated `src/matroska/src/ffmpeg.rs` (or `src/tool-process/` helper) mirroring `src/matroska/src/mux/find.rs` to locate bundled or `PATH` `ffmpeg` and cache its version/codec/filter probe (`ffmpeg -filters`, `ffmpeg -encoders`).
- **Strict output confinement:** Reuse `refuse_subtitles_as_output` and `refuse_input_as_output` (`src/matroska/src/mux/runner.rs:105,121`). AI-initiated `mux.run` / `mux.cut` / `media.burn_video` writes ONLY inside a granted writable folder or project output dir (never overwriting inputs or subtitles, and respecting `ai.exclude` via `src/api/src/file_ops.rs:73-121`). Temporary QA clips (`media.burn_clip`, `media.extract_audio`) live in an app-owned private scratch cache (`ai/clips/<session>/`) with LRU eviction (e.g. 512 MiB cap) and read-only `hikari://clips/<id>` handles.
- **Policy gating (`src/ai/src/policy.rs`):**
  - `media.inspect`, `mux.plan`, `media.extract_audio` (scratch), `media.burn_clip` (scratch, ≤ 60 s cap): `readOnlyHint: true` (no user files modified).
  - `mux.cut`, `mux.run`, `media.burn_video` (writes user-visible output file): `readOnlyHint: false, destructiveHint: false` (asks/judges according to `AgentMode`, never overwrites existing files without explicit `overwrite: true` + confirmation).
- **Progress & cancellation:** Wire `mkvmerge`'s `#GUI#progress N%` (`runner.rs:34-43`) and `ffmpeg`'s `-progress pipe:1` (`out_time_us=...`) directly into MCP `io.modelcontextprotocol/tasks` (`tasks/update`) and `AtomicBool` cooperative cancellation (killing the child process cleanly on `tasks/cancel`).

---

## 4. Fast Programmatic / Code-Driven File & Document Editing

### 4.1 Why JSON Tool Calls Bottleneck Subtitle Editing

A typical 24-minute anime episode has **350–600 dialogue lines** plus **50–300 sign/typesetting/karaoke lines**. Consider four everyday operations:
1. Shift all lines in Act 2 (`> 11:30.00`) by `+1250 ms` and snap gaps `< 120 ms` to keyframes.
2. Convert `\1c&HFFFFFF&` → `\1c&HF0F0F0&\blur0.6` on every line with style `Sign_*`.
3. Generate 60 frame-by-frame `\clip` or `\pos` lines from a motion-track curve.
4. Normalize punctuation/italics/CPS across 400 lines.

With `document_apply` today (`src/ai-sidecar/src/tools/api.json`, schema = **1,069 tokens** per `ai-web-search-and-tool-search.md:31`):
- The model must first read all 500 lines (`lines_list`: ~18k–25k input tokens), then **emit every single modified line verbatim as JSON output tokens** (~20k–30k output tokens!). At $15–$40/1M output tokens and 60–100 tok/s, one bulk transform takes **3–5 minutes and $0.30–$1.20** — and often hits `max_tokens` or silently drops/corrupts lines mid-array!
- Meanwhile, `automation_run` (`src/api/src/automation_ops.rs:163-211`) runs unsandboxed LuaJIT (`docs/automation.md:11`) and therefore **forces a manual user approval dialog on every single call, even in Auto/Full mode** (`catalogue.ts:111`: "after the user reads and approves it; every run asks again").

### 4.2 Architecture Comparison

| Approach | Execution Speed | Token Cost (500-line bulk edit) | Sandbox Safety | Undo / AI Review Integration | Best Use Case |
|---|---|---|---|---|---|
| **A. Line-by-line `document_apply` JSON** (current) | Slow (3–5 min LLM output) | Very High (~25k–50k tokens) | High (typed HA1) | Native (`ReviewChange`) | Small edits (1–10 lines) |
| **B. Unsandboxed `automation_run` LuaJIT** (current) | Very Fast (<50 ms) | Low (~300 tokens) | **Unsafe** (full LuaJIT/FFI/OS/IO; requires manual prompt every run) | Macro undo step | Legacy Aegisub/DependencyControl macros |
| **C. Sandboxed Code Mode (`document_script`) in isolated Bun Worker / QuickJS** | **Very Fast (<50 ms)** | **Very Low (~200–500 tokens)** | **High** (pure data transform: no FS, no network, no `Bun.*`, no `process`, no `eval`/import, strict CPU timeout + memory cap + op cap) | **Native:** produces a typed HA1 `document.apply` changeset → **dry-run diff preview** + single atomic `ReviewChange` / Keep-Undo / Checkpoint! | **Bulk edits, timing math, regex/tag rewrites, karaoke/sign generation, analysis/filtering** |
| **D. Sandboxed Lua subset** (restricted `lua-helper` without `io`/`os`/`ffi`/`package`) | Very Fast (<50 ms) | Low (~300–500 tokens) | Medium-High (requires auditing `mlua` + `hikari-luajit` globals carefully) | Macro undo step | Lua-native fansubbers, `karaskel`/`Yutils` math |
| **E. Direct `.hss` block patch (`hss_patch`) + live compile diagnostics** | Fast (<20 ms) | Low (~200–800 tokens) | **High** (parsed by `hikari-hss` with `ParseLimits` in `src/hss/src/parser.rs:24-40`, never writes arbitrary disk paths) | **Native:** atomic `.hss` session edit + reload + compiler diagnostics returned in the same tool call! | **Authoring/editing `.hss` styles, groups, graphs, effects, motion, mux & chapter blocks** |

### 4.3 Recommended Dual Architecture: Code Mode (`document_script`) + Structured `.hss` Patch (`hss_patch`)

Following Cloudflare's Code Mode (`blog.cloudflare.com`) and Anthropic's Programmatic Tool Calling (`platform.claude.com`) principles, HikariSub should ship **two complementary fast-editing primitives**:

#### 1. `document_script` — Zero-IO Sandboxed TypeScript/JavaScript Code Mode
- **Where it runs:** Inside the already-OS-sandboxed Bun sidecar (`docs/adr/0029-the-ai-sidecar-runs-in-an-os-sandbox.md`), in a dedicated ephemeral **sub-isolate (`Worker` with scrubbed globals + `worker.terminate()` hard timeout, e.g. 2,000 ms CPU / 64 MiB heap / 50,000 mutated-line cap)** — or alternatively `rquickjs` / `boa` inside Rust (`#![forbid(unsafe_code)]` for Boa, or isolated Bun Worker since Bun is already our sidecar runtime with zero new C/Rust FFI deps!).
  - *Security note:* Even inside the OS-sandboxed sidecar, the script worker MUST NOT have access to `Bun`, `process`, `fetch`, `WebSocket`, `require`, `import()`, `SharedArrayBuffer`, or the sidecar's JSON-RPC stdio pipes! Pass the document snapshot in via `postMessage` structured clone, execute the user function `async function run(doc, helpers)` against an immutable-input / diff-recording API, and return **only** the pure JSON list of mutations + console log + query result.
- **Typed In-Memory API provided to the script:**
  - `doc.lines` (array of `{ id, row, comment, unconfirmed, layer, start, end, style, actor, effect, text, translation }`), `doc.styles`, `doc.info`, `doc.selection`, `doc.video` (`fps`, `keyframes`, `width`, `height`, `playResX`, `playResY`).
  - `tags.parse(text)` / `tags.stringify(ast)` / `tags.strip(text)` / `tags.set(text, tag, val)` — typed ASS override-tag helper so models stop writing broken regexes for `\pos`/`\1c`/`\t(...)`!
  - `time.msToAss(ms)`, `time.assToMs(str)`, `time.snapToKeyframe(ms, keyframes, thresholdMs)`.
  - Mutations: `doc.updateLine(id, patch)`, `doc.insertLine(afterId, fields)`, `doc.deleteLine(id)`, `doc.upsertStyle(name, fields)`, `doc.setSelection(ids)`.
  - **Read-only queries too!** If `dryRun: true` (or the script makes zero mutations), `document_script` acts as an ultra-fast **programmatic query/analytics tool** (e.g., "find all dialogue lines > 22 CPS overlapping signs and return top 15 with timestamps") without dumping 500 lines into the LLM's context window!
- **Atomic commit & AI Review:**
  - The sidecar converts the worker's recorded mutations into a single HA1 `document.apply` call at the snapshot's `revision` (with `name: params.summary` for the undo stack), routed through Rust's existing `Policy`, `SwarmScope` check, and `AiReview` (`src/ai/src/ai_review.rs`).
  - Returns `{ revision, dryRun, summary: { updated, inserted, deleted }, diffSample: [...first 20 hunks], returnValue, logs }` — giving the model instant confirmation in ~300 tokens instead of 30,000!

#### 2. `hss_patch` — Structured `.hss` Block Authoring with Live Compiler Diagnostics
- Today `src/api/src/block_ops.rs` only lists `.hss` blocks; models cannot author or patch `.hss` `graph`, `effect`, `motion`, `karaoke`, `template`, `mux`, `chapter`, `edition`, or `group` blocks directly without overwriting the entire `.hss` file via `files.write` (which bypasses live document state and gives zero `.hss` diagnostics).
- Add `hss.patch` (and `hss.check` / `hss.compile_preview`) in `src/api/`:
  - Accepts atomic block-level operations (`upsert_block`, `replace_block`, `delete_block`, `patch_source_range`) identified by stable `HssId` (`src/hss/src/id.rs`), validates via `parse_hss_with_limits` (`src/hss/src/parser.rs:64`) and `hikari-hss-compile` (`src/hss-compile/src/lib.rs:69`), and returns **inline structured diagnostics** (`line`, `column`, `severity`, `kind`, `excerpt`, plus compiled line count/warnings) in the exact same tool call.
  - Commits cleanly through `HssBinding` + `DocumentSession` undo history so the user sees immediate live preview and can Keep/Undo in one click.

---

## 5. Raw Video & Audio Multimodal Models (GPT-6.3 Astra & Peers)

### 5.1 Primary-Source Frontier Model Matrix (Verified 2026-12-25)

| Provider & Model IDs | Native Raw Video Input | Native Raw Audio Input | API Mechanism & Controls | Verified Limits & Pricing (Primary Source) |
|---|---|---|---|---|
| **OpenAI `gpt-6.3-astra`** (released Dec 11, 2026; Responses API) | **Yes — Agentic (`video_read`)** | **Yes (`input_audio`)** | **Video:** `tools: [{ type: "video_read", execution: "server" \| "client" }]` + content `{ type: "input_video_reference", execution, file_id \| video_id }`. Model dynamically queries time ranges, FPS (e.g. 1/2/4 fps), and aligned audio.<br>**Audio:** `{ type: "input_audio", file_id }` (Files API, `purpose: "user_data"`) OR inline `{ type: "input_audio", audio_url: "data:audio/mpeg;base64,..." }`. | **Context:** 1.05M total (922k in, 128k out).<br>**Video:** MP4/WebM; no hardcoded duration ceiling with `video_read`; `execution: "client"` keeps video local with no upload cap (ChatGPT app cap 512 MB). No separate `video_read` fee — billed as standard input tokens for frames + audio read.<br>**Audio:** 1,200 input tok/min (20 tok/s); max 20 min/clip; 100 MiB via `file_id`, 50 MiB inline data URL, 64 MiB decoded audio/request.<br>**Pricing:** Short (≤272k in): $8/1M in, $40/1M out, $0.40/1M cached in. Long (>272k): $16/1M in, $60/1M out. |
| **Google Gemini (`gemini-4-*` Neon/Carbon/Helium/Hydrogen, `gemini-3.8-flash`, `gemini-2.5-*`)** | **Yes — Native multimodal** | **Yes — Native multimodal** | **`@google/genai`:** `inlineData` (<20 MB total request) OR `File API` (`fileData.fileUri`, up to 2 GB/file, 20 GB/project), paired with `videoMetadata: { startOffset, endOffset, fps }` (`fps ∈ (0, 24]`, default `1.0`) and `mediaResolution` (`LOW` ~64–70 tok/frame, `MEDIUM`, `HIGH` ~256–280 tok/frame). Gemini 3/4 also support agentic frame pulling. | **Video formats:** `video/mp4`, `video/webm`, `video/mov`, `video/mpeg`, `video/avi`, `video/x-flv`, `video/mpg`, `video/wmv`. ~100 tok/s at LOW, ~300 tok/s at HIGH @ 1 fps.<br>**Audio:** **32 tokens/sec** (1,920 tok/min), native transcription, diarization, emotion/tone.<br>**Pricing:** Flash ~$0.75–$1.50/1M in; Frontier Gemini 4 ~$1.50–$3.00+/1M in, ~$15/1M out; 75–95% caching discounts. |
| **OpenRouter (`openrouter.ai/api/v1`)** | **Yes (model-dependent)** | **Yes (model-dependent)** | Discoverable via `GET /api/v1/models` `architecture.input_modalities` (`"video"`, `"audio"`).<br>**Video:** `input_video` (base64 data URL for local clips; URLs routed only where backend supports them).<br>**Audio:** `{ type: "input_audio", input_audio: { data, format } }` or `audio_url` data URL (base64 only; HTTP URLs rejected on chat endpoint). | Inherits underlying model limits & pricing (reported in `usage.cost`). |
| **Anthropic Claude (`claude-*-4.5` / `4.6` / `4.7` / `5.5`)** | **No** (not offered as raw video API input as of Dec 2026) | **No** (CLI `/voice` dictation only; no native raw audio token API input documented) | Multi-image frames (`image` base64 blocks) + text/documents; Programmatic Tool Calling (`allowed_callers`) + Tool Search (`defer_loading`). | **Fallback strategy in HikariSub:** automatically synthesize a timestamped PNG keyframe contact-sheet / filmstrip (`video_frame`) + `audio_peaks` / transcript snippet when a Claude model is selected. |

> [!IMPORTANT]
> **Exact `gpt-6.3-astra` `video_read` client-side wire schema verification note:** OpenAI's official docs confirm `tools: [{ type: "video_read", execution: "client" }]`, `input_video_reference` with `execution: "client"` + `video_id`, and `video_read_call` → `video_read_call_output` handoffs. Before writing the TypeScript wire adapter in `src/ai-sidecar/src/providers/openai.ts`, the implementation card MUST inspect the installed `openai` npm package (`7.74.0`+ in `src/ai-sidecar/package.json`) TypeScript definitions (`resources/responses/responses.d.ts`) to lock onto the exact field names of `video_read_call` and `video_read_call_output` rather than guessing field names.

### 5.2 Why `gpt-6.3-astra` `execution: "client"` Is a Breakthrough for HikariSub

Most video-AI apps have to re-encode and upload hundreds of megabytes to a cloud Files API before the model can even look at a 10-second sign. With `gpt-6.3-astra`'s **`execution: "client"`**:
1. The episode MKV **stays on the user's disk** — zero upload wait, zero 512 MB limit, full privacy/ZDR compatibility.
2. HikariSub registers the active video (optionally **with live subtitles composited via `libass` or `VSFilterMod`**!) as a local `video_id` handle.
3. When Astra emits a `video_read_call` asking for `[t0..t1]` at `fps` (plus optional audio), HikariSub's Rust host fulfills it directly from `hikari-media-helper` (FFMS2) + active subtitle renderer in milliseconds and returns `video_read_call_output`!
4. That lets Astra watch an entire 24-minute episode **agentically**: skim at 0.5–1 fps to spot every Japanese sign and scene cut, then zoom in at 4–8 fps on a moving sign or karaoke transition to verify subtitle alignment, lip-sync, and audio overlap!

### 5.3 Wiring Multimodal Video & Audio into `src/ai/`, `src/ai-sidecar/`, and `http_relay.rs`

1. **Capabilities & Catalogue (`src/ai/src/providers.rs:95-99,460-500`, `src/ai-sidecar/src/providers/catalogue.ts:26-31`):**
   - Add `pub audio: bool` to `Capabilities` (both Rust and TypeScript).
   - Parse `modalities.includes("video")` and `modalities.includes("audio")` in `catalogue.ts:26-31` instead of hardcoding `video: false`!
   - Detect `gpt-6.3-astra` (and future `video_read`-capable OpenAI models) as `{ tools: true, vision: true, video: true, audio: true }`, and Gemini 2.5/3/4 models as `{ tools: true, vision: true, video: true, audio: true }`.
2. **Unified Media Parts (`src/ai-sidecar/src/providers/types.ts:26-31`):**
   - Extend `Part` with:
     - `{ type: "audio"; mediaType: string; base64?: string; clipId?: string; durationMs?: number }`
     - `{ type: "video"; mediaType: string; base64?: string; clipId?: string; startMs?: number; endMs?: number; fps?: number; resolution?: "low" | "medium" | "high" }`
     - `{ type: "videoReference"; videoId: string; mode: "raw" | "burned"; durationMs: number; width: number; height: number; fps: number }` (for Astra `execution: "client"`).
3. **Zero-Base64-Bloat Relay Upload (`src/ai/src/http_relay.rs:560-570`):**
   - Extend `_hikari/http.request` with an optional `bodyFileHandle` (pointing to an app-owned scratch clip ID from `media.burn_clip` / `media.extract_audio`, NEVER an arbitrary filesystem path!).
   - Rust streams the multipart/binary file directly from `ai/clips/<id>` to the allowlisted provider endpoint (`https://api.openai.com/v1/files` or `https://generativelanguage.googleapis.com/upload/v1beta/files`), keeping the sidecar socketless (`ADR 0029`) and avoiding the 16 MiB JSON-RPC memory cap.
4. **Role-aware routing (`src/ai/src/providers.rs:20-34`):**
   - Add `Role::Video` (or upgrade `Role::Vision` to support video+audio models) so users can pin `gpt-6.3-astra` or `gemini-4-neon` / `gemini-3.8-flash` specifically for visual QC, sign spotting, and audio timing while keeping Claude/GPT for translation and text reasoning!
5. **Auto-Burn-and-Inspect Tool Flow:**
   - When a model calls `media_burn_clip({ startMs, endMs, burned: true, renderer: "active", resolution: "720p", attachToTurn: true })`:
     - On **Astra / Gemini / video-capable OpenRouter**: attaches the burned MP4 clip (or serves Astra `video_read` directly!) so the model literally **watches and hears** the rendered subtitles in motion!
     - On **Claude / image-only models**: gracefully falls back to a 4–8 frame timestamped PNG filmstrip + `audio_peaks` summary, returning a clear note explaining why frames were returned instead of video.

---

## 6. Best-in-Class `.hss` & App Understanding + Skills over MCP

### 6.1 Authoritative `hikari://` Live Resource Graph

Today `src/ai-sidecar/src/mcp/resources.ts:32-76` exposes only 5 JSON URIs (`documents`, `{id}`, `/lines`, `/styles`, `/info`). Connected agents routinely hallucinate `.hss` syntax, node-effect IDs/port names, command IDs, or active playhead context because none of those are readable as structured MCP resources.

Expand `Resources` to expose a complete, zero-hallucination `hikari://` URI hierarchy:

| Resource URI / Template | MIME Type | Source Crate | Purpose |
|---|---|---|---|
| `hikari://documents` & `hikari://documents/{id}` | `application/json` | `src/api/src/document_ops.rs` | Open documents, paths, format (`ass`/`hss`), revision, counts, active editing target (existing). |
| `hikari://documents/{id}/lines{?offset,limit,style,startMs,endMs}` | `application/json` | `document_ops.rs` | Paginated/filtered lines (avoiding 50k-line full-dump OOMs). |
| `hikari://documents/{id}/styles` & `/info` | `application/json` | `document_ops.rs` | Styles and Script Info (existing). |
| `hikari://documents/{id}/hss` | `text/plain` | `src/hss-session/` | Live serialized `.hss` source of the document (saved or unsaved). |
| `hikari://documents/{id}/blocks` | `application/json` | `src/api/src/block_ops.rs` | All `.hss` blocks (`line`, `style`, `group`, `karaoke`, `template`, `graph`, `effect`, `motion`, `mux`, `chapter`, `edition`, `note`, `include`) with stable `HssId`s. |
| `hikari://documents/{id}/diagnostics` | `application/json` | `src/hss-compile/` + `src/api/src/problem_ops.rs` | Live `.hss` parse/compile errors, missing fonts, broken `textures.image` paths/hashes, and Problems panel items. |
| `hikari://documents/{id}/selection` | `application/json` | `document_ops.rs` + `media_ops.rs` | Active line, selected line IDs, video playhead frame/timestamp, audio selection span. |
| `hikari://media/active` | `application/json` | `src/matroska/src/mux/identify.rs` + `media_ops.rs` | Active video/audio tracks, FPS, resolution, duration, chapters, font attachments, keyframes. |
| `hikari://nodes/catalogue` | `application/json` | `src/api/src/nodes.rs` (`src/node-effects/src/catalogue.rs`) | Complete live node-effects catalogue (all built-in + plugin nodes, ports, parameter schemas, including `textures.image` `#1626`). |
| `hikari://spec/hss` | `text/markdown` | Embedded authoritative spec | Concise, version-pinned `.hss` grammar, block types, escaping rules, `HssId` rules, include/compile semantics, and worked examples. |
| `hikari://app/commands` & `hikari://app/panels` | `application/json` | `src/api/src/application_ops.rs` | Live command registry (menu/toolbar/shortcut IDs) and open/focused dock panels. |
| `hikari://clips/{clipId}` | `video/mp4` / `audio/wav` / `image/png` | Private scratch store | Short-lived rendered QA clips & audio slices referenced by `resource_link` tool results. |

### 6.2 Skills over MCP (`io.modelcontextprotocol/skills`, SEP-2640)

Today `src/ai-sidecar/src/skills/skills.ts:91-96` injects skill names and descriptions into the description of a custom `read_skill` tool, which external MCP clients don't recognize as standard Agent Skills (`agentskills.io`).

**Upgrade to dual-mode discovery (zero breaking changes):**
1. **Advertise `io.modelcontextprotocol/skills` (SEP-2640)** in `server/discover` and `initialize` capabilities (`src/ai-sidecar/src/mcp/server.ts:214-228`):
   ```json
   {
     "capabilities": {
       "tools": { "listChanged": true },
       "resources": {},
       "prompts": {},
       "extensions": {
         "io.modelcontextprotocol/skills": { "directoryRead": true },
         "io.modelcontextprotocol/tasks": {}
       }
     }
   }
   ```
2. **Implement `skills/list` and `skills/get`** returning YAML frontmatter (`name`, `description`, `compatibility`, `metadata`) plus file manifests with byte sizes and **SHA-256 digests** (`Bun.CryptoHasher("sha256")`), serving files through `resources/read` at `skill://<name>/<path>` (`SKILL.md`, `references/*.md`).
3. **Keep `read_skill` as a backwards-compatible fallback** for MCP clients that have not yet implemented SEP-2640, AND expose top workflows via **`prompts/list` + `prompts/get`** so users in Claude Code, Cursor, Zed, and Antigravity get instant `/hikari:*` slash commands.
4. **Preserve HikariSub's security boundary:** User (`.hikari/skills`) and project skills always carry origin metadata and never grant permissions or bypass `src/ai/src/policy.rs` (`skills.ts:41-44`).

### 6.3 Expanded Curated Bundled Skills (3 → 8)

Expand `src/ai-sidecar/skills/` (`bundled.ts:14-18`) from 3 skills to 8 focused, progressive-disclosure skills (each with a crisp `SKILL.md` + `references/` files loaded only on demand):

1. **`hss-authoring` (NEW):** `.hss` block grammar, stable IDs, includes, style/group/chapter/mux blocks, `hss_patch` + live `hikari://documents/{id}/diagnostics` compile loop.
2. **`node-effects` (NEW):** Building node-effect graphs (`effects_edit` → `effects_preview` → `effects_save` → `effects_apply`), procedural textures (`textures.noise`, `textures.pattern`, `textures.cells`), **`textures.image` (`#1626`)** relative path & SHA-256 handling, and karaoke layout nodes.
3. **`typesetting` (UPGRADED):** Adds burned preview-clip visual QA (`media_burn_clip` for moving/animated signs), `VSFilterMod` vs `libass` parity notes, and `textures.image` sign fills.
4. **`karaoke-templater` (EXISTING + UPDATED):** Adds node-effects karaoke graph guidance alongside Lua templater syntax.
5. **`translation` (EXISTING + UPDATED):** Adds audio/video context inspection (speaker tone, onscreen signs, Honya `GLOSSARY.md`/`CHARACTERS.md`/`STYLE.md` discipline).
6. **`video-cut-mux-burn` (NEW):** Inspecting MKVs (`media_inspect`), font collection & verification (`mux_plan`), lossless cut-and-mux (`mux_cut`), and hardsub preview clips (`media_burn_clip`).
7. **`bulk-code-edit` (NEW):** Writing fast, deterministic, dry-run-verified `document_script` Code Mode transforms instead of slow multi-turn `document_apply` loops.
8. **`episode-swarm` (NEW — `$swarm`-structured):** Complete coordinator + specialist roster playbook for full-episode Honya translation + typesetting + karaoke + visual QC + MKV muxing (detailed in §7).

---

## 7. End-to-End Typesetting & Translation (Honya) Swarm — `$swarm`-Structured Engine, Skill & UI Event Contract

### 7.1 Why a `$swarm` Architecture Fits Full-Episode Subtitling Better Than Depth-1 `agent_delegate`

HikariSub's current `agent_delegate` (`src/ai/src/tasks.rs`) is a fire-and-forget parent→child RPC limited to 4 workers and `document.apply` only. Full-episode fansubbing/localization is an inherently **collaborative, multi-stage, cross-disciplinary pipeline** where:
- **Translators** (sharded by Act/Scene) discover terminology and character voice nuances that **other translators, the TLC editor, and typesetters** must immediately see (e.g., an organization's name on a storefront sign must match the spoken dialogue in `GLOSSARY.md`!).
- **Typesetters** (sharded by sign/scene) need `typeset_*`, `effects_*`, `hss_patch`, `video_frame`, and `media_burn_clip` — NOT just `document.apply`.
- **QC Verifiers** watch burned video clips and screenshots, post timestamped defects (`@typesetter-2 sign at 04:12 clips right edge`), and wake **only** that sleeping worker to fix it — costing zero tokens while everyone else sleeps!
- **Rate limits & model specialization** require pinning different models per role AND live-switching a worker's model mid-episode without losing its conversation history.

This maps 1-to-1 onto the **Antigravity `$swarm` architecture** (`swarm_pane/SKILL.md`, `swarm_monitor/SKILL.md`):

### 7.2 Core `$swarm` Runtime & Board Architecture

#### A. Shared Message Board (`src/ai/src/swarm/board.rs`)
- **Append-only `#seq`-numbered log** persisted inside the Swarm session folder (`ai/swarms/<swarm-id>/board.jsonl` + `plan.json` + `roster.json`).
- **Channels:** `#main` (default), plus optional topic channels (`#translation`, `#typesetting`, `#qc`, `#mux`). Workers see `#main` and their assigned channels; the coordinator, user, and `monitor` see all channels (matching `swarm_monitor/SKILL.md:72-78`).
- **Event-driven `@mention` wakeup (zero cost when sleeping):**
  - Worker states: `working` (mid-turn), `waiting` (parked via `swarm_wait`, consuming **zero tokens & zero compute**), `stopped` (saved across app restarts; revived automatically by any `@mention`), `done`, `killed` (permanent).
  - Posting `@typesetter-2 fix sign at 04:12` wakes ONLY `typesetter-2` with all unread posts since its `read_seq` cursor!
- **Structured Visual Timeline Posts (`swarm_pane/SKILL.md:36-50`):**
  - Workers flag visual milestones on their own line:
    - `Screenshot: hikari://clips/<id> | @04:12.400 Shop sign perspective matched`
    - `Clip: hikari://clips/<id> | @04:10–04:18 Moving train sign burned (VSFilterMod)`
  - Rust parses these lines automatically to populate the GPUI Swarm Overview's **Visual QA Timeline**!

#### B. Coordinator Control Tool (`swarm`) & Worker Tools (`board_read`, `board_post`, `swarm_wait`)
Exposed BOTH inside HikariSub's built-in sidecar AND over MCP (gated by explicit user Swarm approval):
- `swarm` actions:
  - `title`: Set swarm title & initialize `plan.json` (`goal.title`, `goal.line`, `tasks`, `threads` work-groups).
  - `add`: Spawn a named worker (or sharded group `<name>-1..N` via `tasks: [...]`), pinned to a `ModelRef` (provider + model, or external agent), with a `SwarmScope` lease, channel subscriptions, optional `fork: "<member>"`, and public `brief` posted to the board as `@<name>`.
  - `status`: Table of live members with `model`, `state`, `parked_on`, `read_seq`, `last_post`, `scope`, and live token/cost usage.
  - `model`: **Live model switch** on a `waiting`/`stopped` worker (or group, or coordinator) — changes its `ModelRef` while preserving full conversation history and board cursor, notifying it to resume any unfinished work.
  - `kill`: Permanently terminates a worker after verifying its pending edits are committed/staged.
- Worker board primitives:
  - `board_read({ since, channel? })`, `board_post({ to, channel?, body })`, `swarm_wait({ since, mentions_only })`.

#### C. Episode Production Roster (`episode-swarm` Skill)

| Roster Member | Sharding | `SwarmScope` Lease | Recommended Pinned Model Role | Core Responsibilities |
|---|---|---|---|---|
| `coordinator` | 1 | `Orchestrator` (writes `plan.json`, approves merges) | Frontier reasoning (`Claude` / `GPT` / `Gemini 4`) | Inspects episode (`media_inspect`, `lines_list`, `blocks_list`), detects acts/scenes/signs, writes `plan.json`, spawns & coordinates specialists, handles escalations, posts `[done]`. |
| `glossary-bible` | 1 | `HonyaFiles` (`PROJECT.md`, `GLOSSARY.md`, `CHARACTERS.md`, `STYLE.md`) | Strong reasoning / Translator model | Runs Honya pre-pass across full episode, locks recurring names/terms/honorifics/speech styles, publishes authoritative glossary updates on `#translation` & `#main` so translators and typesetters stay 100% consistent. |
| `honya-translator-1..N` | Sharded by Act / Scene (e.g. 3–4 acts) | `LineFieldScope(doc, act_line_ids, fields: [text, translation, unconfirmed])` | `[translation] translator` model | Runs Honya chunked translation + deterministic `auditLine` (preserving `⟦n⟧` markers & controlled terms) on its assigned scene lines; posts new term/character proposals to `@glossary-bible`. |
| `tlc-editor` | 1 | `LineFieldScope(doc, all_dialogue_ids, fields: [text, translation, unconfirmed])` (active after translators finish) | `[translation] reviewer` model | Whole-episode Honya coherence sweep + Translation Check (TLC): checks cross-act drift, honorifics, tone, CPS/reading speed, and flags ambiguous lines as `Unconfirmed`. |
| `typesetter-1..N` | Sharded by Sign / Scene span | `BlockAndLayerScope(doc, sign_styles, new_lines_only: true)` (cannot mutate dialogue!) | Video/Vision model (`gpt-6.3-astra` / `gemini-4-*`) + deterministic solvers | Spots signs (via `video_read` or keyframes), creates `.hss` blocks / node-effects (`textures.image`, gradients, motion) / `typeset_perspective` + `typeset_check` + `typeset_apply`, posts `Screenshot:` & `Clip:` QA artifacts. |
| `karaoke-kfx` *(optional)* | 1 | `BlockAndLayerScope(doc, op_ed_styles)` | Fast coding model + `node-effects` / `karaoke_*` | Times syllables (`karaoke_onsets`, `karaoke_snap`, `karaoke_furigana`) and authors OP/ED karaoke templates or node-effect graphs. |
| `qc-verifier` | 1 | `ReadOnly` (plus `problems.set` / board posts) | Raw Video+Audio model (`gpt-6.3-astra` / `gemini-4-*`) | Runs automated checks (`problems_list`, `typeset_check`, `karaoke_check`, `mux_plan` glyph check) AND watches burned `media_burn_clip` previews for overlaps, clipping, timing drift, and audio sync; `@mentions` exact owning worker on defects. |
| `muxer` *(optional)* | 1 | `MuxOutput` (writes final MKV after user approval) | Fast model | Collects & subsets fonts, verifies chapters, runs `mux_plan` → `mux_run`, verifies output MKV integrity. |
| `monitor` *(optional)* | 1 | `ReadOnly` (never edits) | Cheapest/fastest model (`flash` / `mini`) | Exact `swarm_monitor/SKILL.md` protocol: wakes on 3-min daemon timer, detects all-waiting stalls/unanswered `@mentions`, pings the single member who can unstick it, goes dormant when idle or `[done]`. |

### 7.3 Disjoint Ownership & Conflict-Free Automatic Rebasing (`SwarmScope` + `SwarmMerge`)

Solving the HA1 whole-document `revision` collision problem (`docs/research/multi-agent-orchestration.md:107-111`, `src/ai/src/tasks.rs:154-179`):

1. **Rich `SwarmScope` variants (replacing `tasks.rs`'s `document.apply`-only restriction):**
   - `LineFieldScope { document, lines: BTreeSet<LineId>, fields: FieldMask }` — translators can edit `text`/`translation`/`unconfirmed` on their act's lines, and can run `document_script` as long as every emitted mutation stays inside their scope!
   - `SignBlockScope { document, allowed_styles: BTreeSet<String>, time_range: (i64, i64), may_insert: true, may_edit_own_lines: true }` — typesetters can call `typeset_apply`, `effects_save`, `effects_apply`, `hss_patch`, `document_apply`, and `document_script` for lines/blocks they created or own, **never touching dialogue lines owned by translators**.
   - `HonyaFilesScope { project_dir }` — only `glossary-bible` (and `tlc-editor` for notes) writes `GLOSSARY.md` / `CHARACTERS.md` / `STYLE.md` / `PROJECT.md` via Honya's controlled-term-preserving serializer (`honya.ts:171-220`), preventing race conditions on shared glossary files.
   - `ReadOnly` — `qc-verifier` and `monitor` can inspect everything, render frames, and burn scratch QA clips, with zero document mutation rights.
2. **Automatic non-overlapping patch rebasing (`src/ai/src/swarm_merge.rs`):**
   - When worker W submits a write targeting `base_revision < current_revision`, Rust walks the `ReviewChange` history (`src/ai/src/ai_review.rs:34-46`) between `base_revision` and `current_revision`.
   - If the touched `(LineId, Field)` / `HssId` sets are **strictly disjoint** (using `hikari-hss`'s semantic block merge in `src/hss/src/merge/` for `.hss` files and line-ID/field tracking for `.ass`), Rust automatically rebases W's patch onto `current_revision` and applies it atomically as one `ReviewChange` attributed to `caller = "swarm:<swarm_id>:<worker>"`!
   - If any target line/field/block **was** modified since `base_revision`, Rust rejects with a structured `merge_conflict` payload naming the exact conflicting line IDs and the worker who edited them, so the coordinator or worker reconciles cleanly.
   - **Undo & Review guarantees preserved:** Every worker's changes appear in HikariSub's existing `AiReview` panel grouped by worker & stage, with one-click per-line or per-worker **Keep / Undo** and full **Restore Checkpoint** to before the Swarm started!
3. **Cost, Mode & Concurrency Guards:**
   - Configurable swarm concurrency cap (default `6` active workers, up from `4` in `tasks.rs:6`, because sleeping `waiting` workers cost nothing and don't consume active slots!).
   - Mode ceiling strictly inherited (`worker.mode <= coordinator.mode`), single aggregated cost meter enforced against session soft cap + daily hard cap (`ADR 0024`), and global **Emergency Stop All** button cancelling every running worker and active MCP Task immediately.

### 7.4 Typed Swarm Data & Event Contract (Handoff Seam to GPUI UI)

> [!NOTE]
> The visual design, GPUI layout/wireframes, thread-management UX (`hikari-thread-store`), and GPUI implementation cards for the redesigned AI Panel & Swarm UI live in the companion research document [`docs/research/ai-panel-and-threads-redesign.md`](ai-panel-and-threads-redesign.md). This section defines the **backend data & event contract** owned by `src/ai/src/swarm/` that the GPUI layer subscribes to and drives.

#### A. Snapshot & Incremental Event Projection (`SwarmProjection` + `SwarmEvent`)
Following `t3code`'s snapshot-plus-cursor projection model (`docs/research/multi-agent-orchestration.md:88-90`) so the GPUI UI never polls files or rebuilds state from scratch:

```rust
pub struct SwarmSnapshot {
    pub swarm_id: String,
    pub title: String,
    pub state: SwarmRunState,                 // Running | Paused | Done | Stopped | Failed
    pub plan: Option<SwarmPlan>,              // parsed from plan.json (goal, tasks, work-group threads)
    pub workers: Vec<WorkerSnapshot>,         // name, role, state, model_ref, scope_label, read_seq, cost_usd, tokens
    pub board_head_seq: u64,
    pub timeline: Vec<VisualQaArtifact>,      // parsed from Screenshot: and Clip: board posts
    pub budget: SwarmBudgetSnapshot,          // spent_usd, soft_cap_usd, daily_remaining_usd
    pub honya: Option<HonyaLiveSnapshot>,     // glossary/character counts, newly discovered terms, unconfirmed count
}

pub struct VisualQaArtifact {
    pub seq: u64,                             // originating board message #seq
    pub worker: String,                       // e.g. "typesetter-1" or "qc-verifier"
    pub kind: ArtifactKind,                   // Screenshot { clip_id } | BurnedClip { clip_id, duration_ms, renderer }
    pub timestamp_ms: i64,                    // video playhead target for 1-click seek
    pub caption: String,
    pub status: QaArtifactStatus,             // Pending | Approved | FixRequested { fix_seq }
}
```

- **Incremental events (`SwarmEvent`)** pushed to subscribers: `PlanUpdated`, `WorkerUpdated { worker }`, `BoardPosted { entry }` (with `#seq`, `from`, `channel`, `mentions`, `body`, `artifacts`), `ArtifactStatusChanged { seq, status }`, `HonyaUpdated { added_terms, added_characters, unconfirmed_lines }`, `BudgetUpdated`, `SwarmTerminal { state, reason }`.
- **Cache-friendly invalidation:** `SwarmController` emits coarse-grained notifications only on state transitions or throttled 100 ms token/progress ticks so retained GPUI views (`AnyView::cached`, `src/dock/src/chrome.rs:342-349`) stay warm during video playback.

#### B. UI → Runtime Command Contract (`SwarmCommand`)
Every interactive control in the redesigned GPUI Swarm Overview, Visual QA Timeline, Shared Board, and Honya Review tabs maps to one typed command on `SwarmController`:

| Command | Triggered By (GPUI UI) | Backend Action |
|---|---|---|
| `PostUserMessage { channel, to_mentions, body }` | Shared Board composer (`@worker` mention) | Appends `#seq` post as `user`, wakes mentioned sleeping/stopped workers immediately. |
| `SwitchWorkerModel { worker, target: ModelRef, reason }` | 1-click Switch Model menu on a worker row | Runs `swarm.model` live switch preserving conversation history & board cursor. |
| `SetArtifactStatus { seq, Approved \| RequestFix { note } }` | Visual QA Timeline Approve / Request Fix | Updates artifact status; on `RequestFix`, posts `@<worker> [fix @<ts>] <note>` to the board and wakes the worker. |
| `UpdateHonyaTerm { term, policy, target? }` | Honya & Review live glossary Lock / Forbid / Edit | Persists via `ProjectReference` (`honya.ts`) and broadcasts an authoritative update to `#translation`. |
| `PauseSwarm` / `ResumeSwarm` / `KillWorker { worker }` / `StopAll` | Header & worker controls | Pauses/resumes dispatch, kills one worker after staging edits, or cancels every running worker + active MCP Task (`mkvmerge`/`ffmpeg`). |

---

## 8. Proposed `v0.1.0-beta.9` Issue Cards (Backend Harness, MCP, Media, Multimodal & Swarm Runtime)

The backend harness work breaks cleanly into **9 independently mergeable issue cards**. Cards **AI-B9-1 through AI-B9-7** form the cohesive `v0.1.0-beta.9` backend milestone; **AI-B9-8 and AI-B9-9** are separable follow-ups (late `beta.9` or `beta.10`). All GPUI AI Panel redesign, thread-management UX, and Swarm Panel visual layout cards are scoped separately in [`docs/research/ai-panel-and-threads-redesign.md`](ai-panel-and-threads-redesign.md) and consume the `SwarmSnapshot` / `SwarmEvent` / `SwarmCommand` contract from `AI-B9-6` and the `hikari://clips/<id>` artifacts from `AI-B9-4`.

### Dependency Graph

```mermaid
flowchart LR
    C1["AI-B9-1: MCP 2026-07-28 Upgrade\n(Progressive Tools, Annotations,\noutputSchema, Tasks, Prompts)"]
    C2["AI-B9-2: Rich hikari:// Resources,\nSEP-2640 Skills & 7 Core Skills"]
    C3["AI-B9-3: Sandboxed Code Mode\n(document_script) & hss_patch"]
    C4["AI-B9-4: Media Inspect, MKV Cut/Mux\n& Dual-Renderer Hardsub Burn-in"]
    C5["AI-B9-5: Native Video/Audio Models\n(GPT-6.3 Astra, Gemini, OpenRouter\n& Zero-Bloat Relay Streaming)"]
    C6["AI-B9-6: Swarm Runtime, Shared Board,\nSwarmScope, Rebase & UI Contract"]
    C7["AI-B9-7: Episode Swarm Skill\n(Honya + Typesetting + QC + Mux)"]
    C8["AI-B9-8 (Follow-up): Full-Episode\nHardware-Accelerated Burn Export"]
    C9["AI-B9-9 (Follow-up): External MCP\nClient Audio/Video + Tasks Support"]
    UI["Companion GPUI Cards\n(ai-panel-and-threads-redesign.md)"]

    C1 --> C2
    C1 --> C4
    C4 --> C5
    C1 --> C6
    C3 --> C6
    C5 --> C7
    C6 --> C7
    C2 --> C7
    C4 --> UI
    C6 --> UI
    C4 --> C8
    C1 --> C9
```

---

### Core `v0.1.0-beta.9` Cards

#### `AI-B9-1` — MCP `2026-07-28` Server Upgrade: Progressive Disclosure, Full Annotations, `outputSchema`, Prompts & Async Tasks
- **Priority:** P0 (Foundation) · **Dependencies:** None
- **Crates / Paths:** `src/api/data/reference-v1.json`, `src/ai-sidecar/tools/gen-api.ts`, `src/ai-sidecar/src/mcp/server.ts`, `src/ai-sidecar/src/tools/catalogue.ts`, `src/ai-sidecar/src/tools/toolset.ts`, `src/ai/src/mcp_server.rs`
- **Scope:**
  - Switch external MCP `tools/list` default from `list(true)` (95+ tools) to `"progressive"` profile (~20–24 core tools + `search_tools`, ≤ 4,500 tokens), with optional `?profile=progressive|code-mode|full` and `?groups=...` query/header support and `notifications/tools/list_changed` for legacy clients.
  - Generate `destructiveHint`, `idempotentHint`, `openWorldHint`, `title`, and JSON Schema `outputSchema` + `structuredContent` for all HA1 tools.
  - Implement `io.modelcontextprotocol/tasks` (`tasks/get`, `tasks/update`, `tasks/cancel`) for long-running operations.
  - Implement `prompts/list` & `prompts/get` for curated slash-command workflows, plus `audio` and `resource_link` content blocks in `CallToolResult`.
  - Upgrade `kInstructions` to a concise ~250-token operating guide.
- **Acceptance Criteria:**
  - External MCP `tools/list` default payload measures ≤ 4,500 tokens (`o200k_base`) in a sidecar unit test; `search_tools` discovers and allows calling any non-core group tool on both MCP `2026-07-28` stateless and legacy `2025-11-25` clients.
  - Every tool in `tools/list` carries accurate `annotations` and `outputSchema`; `tools/call` returns matching `structuredContent`.
  - Long-running mock task completes via `tasks/get` polling and cancels cleanly via `tasks/cancel`.
- **Security / Sandbox Invariants:** Host `src/ai/src/policy.rs` remains the sole authority for permissions regardless of MCP profile or tool annotations; bearer token + loopback/pipe auth unchanged.

#### `AI-B9-2` — Authoritative `hikari://` Resources, SEP-2640 Skills over MCP & Curated Skill Suite
- **Priority:** P0 · **Dependencies:** `AI-B9-1`
- **Crates / Paths:** `src/ai-sidecar/src/mcp/resources.ts`, `src/ai-sidecar/src/mcp/server.ts`, `src/ai-sidecar/src/skills/`, `src/ai-sidecar/skills/`, `src/api/src/block_ops.rs`, `src/api/src/problem_ops.rs`, `src/api/src/media_ops.rs`
- **Scope:**
  - Expand `hikari://` resources: `documents/{id}/hss`, `/blocks`, `/diagnostics`, `/selection`, filtered `/lines`, `media/active`, `nodes/catalogue` (including `#1626` `textures.image`), `spec/hss`, `app/commands`, `app/panels`, and `clips/{clipId}`.
  - Implement SEP-2640 `io.modelcontextprotocol/skills` (`skills/list`, `skills/get` with byte sizes + SHA-256 digests, and `resources/read` for `skill://<name>/<path>`) while retaining `read_skill` fallback.
  - Author & bundle 4 new curated skills alongside upgraded existing 3 (`hss-authoring`, `node-effects`, `typesetting`, `karaoke-templater`, `translation`, `video-cut-mux-burn`, `bulk-code-edit`; `episode-swarm` ships in `AI-B9-7`).
- **Acceptance Criteria:**
  - `skills/list` and `skills/get` return valid SEP-2640 manifests with verified SHA-256 digests; `resources/read` serves every `skill://` file and `hikari://` resource.
  - `hikari://documents/{id}/diagnostics` reflects live `.hss` parse/compile errors and `textures.image` validation problems.
  - `hikari://nodes/catalogue` includes `textures.image` and matches `src/node-effects/src/catalogue.rs`.
- **Security / Sandbox Invariants:** Included `.hss` files and user/project skills respect `may_read` / `ai.exclude` confinement (`file_ops.rs:73-155`); `skill://` rejects path traversal (`..`, absolute paths); skills never elevate permissions.

#### `AI-B9-3` — Fast Programmatic Editing: Sandboxed Code Mode (`document_script`) & Structured `.hss` Patch (`hss_patch`)
- **Priority:** P0 · **Dependencies:** `AI-B9-1`
- **Crates / Paths:** `src/ai-sidecar/src/tools/code_mode.ts` (new), `src/ai-sidecar/src/tools/code_worker.ts` (new), `src/api/src/block_ops.rs`, `src/api/src/operations.rs`, `src/hss-compile/`, `src/ai/src/policy.rs`
- **Scope:**
  - Add `document_script` Code Mode tool: executes AI-authored JS/TS against a typed in-memory Document + ASS tag AST + keyframe helper snapshot inside an isolated Bun `Worker` with scrubbed globals, hard 2 s timeout, 64 MiB memory bound, and 50,000-line mutation cap.
  - Support `dryRun: true` (returns diff sample + return value with zero document writes) and atomic apply (emits one HA1 `document.apply` transaction into `AiReview` / single undo step).
  - Add `hss.patch` and `hss.check` HA1 operations for structured `.hss` block upsert/replace/delete by `HssId` with immediate `hikari-hss-compile` diagnostics returned in the same call.
- **Acceptance Criteria:**
  - Shifting/modifying 500 lines via `document_script` completes in < 100 ms locally, produces one atomic undo step and `ReviewChange`, and rolls back cleanly.
  - Escape attempts inside `document_script` (`fetch`, `Bun.file`, `process`, `import`, infinite loops, huge allocations) fail deterministically inside the worker without crashing or leaking sidecar state.
  - `hss.patch` updates a `.hss` block and returns live parse/compile diagnostics without touching disk until saved.
- **Security / Sandbox Invariants:** Zero FS, zero network, zero IPC/env access inside the script worker; all emitted mutations pass through Rust HA1 validation, `Policy`, and `SwarmScope` enforcement.

#### `AI-B9-4` — Full Video/Audio Pipeline: `media.inspect`, MKV Cut-and-Mux (`mux.*`), Audio Slice & Dual-Renderer Hardsub Burn-in (`media.burn_clip`)
- **Priority:** P0 · **Dependencies:** `AI-B9-1` (MCP Tasks for async progress/cancel)
- **Crates / Paths:** `src/matroska/src/mux/`, `src/matroska/src/ffmpeg.rs` (new), `src/api/src/media_ops.rs`, `src/api/src/mux_ops.rs` (new), `src/api/src/operations.rs`, `src/ai/src/policy.rs`, `src/ai-sidecar/src/tools/catalogue.ts`
- **Scope:**
  - Expose `media.inspect` (streams, codecs, BCP 47 languages, flags, chapters, attachments, keyframes) and `media.extract_audio` (time-range audio clip to private scratch store, returning `clipId` + optional MCP `audio` block).
  - Expose `mux.plan` (dry-run with automatic font collection, subsetting & glyph check), `mux.cut` (fast lossless `mkvmerge --split parts:<start>-<end>`), and `mux.run` (full MKV mux via `src/matroska/src/mux/runner.rs`).
  - Implement `media.burn_clip` (5–60 s hardsub preview clip): supports both exact-parity piped `media-helper` + `libass`/`VsFilterModRenderer` → `ffmpeg` (default for QA parity!) and fast `ffmpeg` `ass=` + `fontsdir=` staged in a clean ASCII temp dir.
  - Add private clip scratch store (`ai/clips/`) with 512 MiB LRU eviction and `hikari://clips/<id>` resource serving.
- **Acceptance Criteria:**
  - Integration tests verify `media.inspect`, `mux.plan`, lossless `mux.cut` (verifying output tracks/fonts/duration with `mkvmerge -J`), `media.extract_audio`, and `media.burn_clip` with both `libass` and `vsfiltermod` renderers.
  - Progress percentages stream through MCP Tasks and cancellation terminates child `mkvmerge`/`ffmpeg` cleanly without leaving partial files behind.
- **Security / Sandbox Invariants:** Zero shell invocation (`Command::new` argv-only); ASCII temp dir staging eliminates FFmpeg filtergraph injection; output confined to granted writable folders or private scratch dir (`refuse_subtitles_as_output`, `refuse_input_as_output`, `ai.exclude`).

#### `AI-B9-5` — Native Video & Audio Multimodal Models (`gpt-6.3-astra`, Gemini 4 / 3.8 / 2.5, OpenRouter) & Zero-Bloat Relay Streaming
- **Priority:** P1 · **Dependencies:** `AI-B9-4`
- **Crates / Paths:** `src/ai/src/providers.rs`, `src/ai/src/http_relay.rs`, `src/ai-sidecar/src/providers/types.ts`, `src/ai-sidecar/src/providers/catalogue.ts`, `src/ai-sidecar/src/providers/openai.ts`, `src/ai-sidecar/src/providers/gemini.ts`, `src/ai-sidecar/src/providers/anthropic.ts`, `src/ai-sidecar/src/agent/session.ts`
- **Scope:**
  - Add `audio: bool` to `Capabilities`; parse OpenRouter `input_modalities` for `"video"` and `"audio"` (removing hardcoded `video: false` at `catalogue.ts:30`); mark `gpt-6.3-astra` and Gemini 2.5/3/4 as video+audio capable.
  - Implement OpenAI Responses API **`gpt-6.3-astra`**:
    - `input_audio` (inline data URL ≤ 50 MiB or Files API `file_id`),
    - `video_read` with **`execution: "client"`** (primary local-first path: HikariSub serves frame + audio windows directly from `media-helper` + active subtitle renderer with zero upload!) AND `execution: "server"` fallback via Files API (exact `video_read_call`/`video_read_call_output` types verified against `openai` 7.74.0+ SDK definitions).
  - Implement Google Gemini video/audio parts (`inlineData` <20 MB, File API >20 MB, `videoMetadata { startOffset, endOffset, fps }`, `mediaResolution`) and OpenRouter `input_video`/`input_audio`.
  - Add `bodyFileHandle` streaming to `src/ai/src/http_relay.rs` so large clip uploads stream directly from `ai/clips/<id>` over TLS without base64-bloating the 16 MiB JSON-RPC pipe.
  - Add transparent keyframe-filmstrip + `audio_peaks` fallback when a video/audio QA tool runs on a non-video model (e.g., Anthropic Claude).
- **Acceptance Criteria:**
  - Mock-provider tests verify exact wire payloads for `gpt-6.3-astra` (`video_read` client & server, `input_audio`), Gemini (`videoMetadata`, `mediaResolution`, File API upload via `bodyFileHandle`), OpenRouter (`input_video`/`input_audio`), and Claude filmstrip fallback.
  - Sidecar retains zero direct sockets (`ADR 0029` sandbox tests pass unchanged).
- **Security / Sandbox Invariants:** `bodyFileHandle` only accepts opaque clip IDs registered in `ai/clips/` (never arbitrary paths); provider allowlist & key-injection rules in `http_relay.rs` enforced identically for file uploads.

#### `AI-B9-6` — `$swarm` Runtime: Shared Board, `@mention` Wakeup, Live Model Switching, `SwarmScope`, Conflict-Free Rebasing & UI Projection Contract
- **Priority:** P1 · **Dependencies:** `AI-B9-1`, `AI-B9-3`
- **Crates / Paths:** `src/ai/src/swarm/` (new: `mod.rs`, `board.rs`, `roster.rs`, `scope.rs`, `merge.rs`, `projection.rs`), `src/ai/src/tasks.rs`, `src/ai/src/ai_review.rs`, `src/ai-sidecar/src/swarm/` (new), `src/ai-sidecar/src/mcp/server.ts`
- **Scope:**
  - Implement persisted `#seq` Shared Message Board (`board.jsonl`, `plan.json`, `roster.json`) with channels (`#main`, `#translation`, `#typesetting`, `#qc`), `@mention` wakeup, zero-cost `waiting` state, and restart recovery (`stopped` → revived on mention).
  - Implement `swarm` control tool (`title`, `add` with `tasks`/`n`/`fork`/pinned `ModelRef`/`SwarmScope`, `status`, live `model` switch preserving conversation history, `kill`) and worker tools (`board_read`, `board_post`, `swarm_wait`), exposed both internally and over MCP.
  - Replace `tasks.rs:163`'s `document.apply`-only restriction with typed `SwarmScope` leases (`LineFieldScope`, `SignBlockScope`, `HonyaFilesScope`, `ReadOnly`, `MuxOutput`) and automatic non-overlapping patch rebasing (`merge.rs`) across concurrent workers.
  - Parse `Screenshot:` and `Clip:` board lines into `VisualQaArtifact`s and expose the `SwarmSnapshot` / `SwarmEvent` / `SwarmCommand` contract (§7.4) consumed by the GPUI Swarm UI cards in [`ai-panel-and-threads-redesign.md`](ai-panel-and-threads-redesign.md).
- **Acceptance Criteria:**
  - Two concurrent workers (one translating dialogue lines, one typesetting signs with `typeset_apply` / `effects_apply` / `hss_patch`) commit without `stale_revision` failures, creating separate per-worker `ReviewChange`s with full Keep/Undo and checkpoint restore.
  - Overlapping writes to the same `(LineId, Field)` reject cleanly with a structured conflict payload.
  - Live `swarm.model` switches a `waiting` worker from Provider A to Provider B and resumes its conversation seamlessly; aggregated cost cap stops the entire swarm when reached.
  - Projection tests verify `SwarmSnapshot`, incremental `SwarmEvent` ordering, and `SetArtifactStatus::RequestFix` waking the owning worker via `@mention`.
- **Security / Sandbox Invariants:** Worker `AgentMode` never exceeds coordinator mode; `HonyaFilesScope` never bypasses controlled-term locks or `ai.exclude`; external MCP callers cannot spawn a swarm without explicit user approval.

#### `AI-B9-7` — End-to-End `episode-swarm` Skill (Honya Translation + Typesetting + Karaoke + Visual QC + Mux + Stall Monitor)
- **Priority:** P1 · **Dependencies:** `AI-B9-2`, `AI-B9-5`, `AI-B9-6`
- **Crates / Paths:** `src/ai-sidecar/skills/episode-swarm/` (new: `SKILL.md`, `references/roles.md`, `references/honya-protocol.md`, `references/monitor.md`), `src/ai-sidecar/src/skills/bundled.ts`, `src/ai-sidecar/src/translate/`
- **Scope:**
  - Ship the `$swarm`-structured `episode-swarm` skill (and built-in Honya tool bridge so `honya-translator-*` and `glossary-bible` reuse `auditLine` and `ProjectReference` from `src/ai-sidecar/src/translate/` directly!).
  - Define exact role briefs, sharding rules (Act/Scene dialogue splits vs Sign/Scene typesetting splits), per-role model selection defaults (Honya `[translation]` models for TL/TLC, video+audio model for TS/QC, fast model for `monitor`), `plan.json` schema, `Screenshot:`/`Clip:` QA verification loop, and optional `monitor` stall-breaker rules (3-min daemon tick, dormant on `[done]`/idle).
  - Expose `episode-swarm` via both `read_skill` and SEP-2640 `skills/list` + MCP prompt `/hikari:episode-swarm`.
- **Acceptance Criteria:**
  - End-to-end scripted mock-provider test runs a full mini-episode swarm (`coordinator` → `glossary-bible` → 2 sharded `honya-translator-*` + 1 `typesetter-1` → `qc-verifier` with `Clip:` defect + fix roundtrip → `[done]`), verifying locked Honya terms, disjoint edits, and zero stalls.

---

### Separable Follow-Up Cards (Late `beta.9` or `beta.10`)

#### `AI-B9-8` — Full-Episode Hardsub Export (`media.burn_video`) with Hardware Encoder Discovery
- **Priority:** P2 (Follow-up) · **Dependencies:** `AI-B9-4`
- **Crates / Paths:** `src/matroska/src/ffmpeg.rs`, `src/api/src/mux_ops.rs`, `src/mkv-panel/`
- **Scope:** Extend `media.burn_clip` to full-episode hardsub export with NVENC/VAAPI/VideoToolbox/QSV auto-detection, CRF/bitrate presets, audio passthrough/re-encode options, and UI entry point in the MKV/Export panel. Separated from `AI-B9-4` so AI visual QA (`media.burn_clip`, ≤ 60 s) ships early without waiting on cross-platform hardware encoder matrices.

#### `AI-B9-9` — External MCP Client Multimodal (`audio`/`resource_link`) & Tasks Consumption
- **Priority:** P2 (Follow-up) · **Dependencies:** `AI-B9-1`, `AI-B9-5`
- **Crates / Paths:** `src/ai-sidecar/src/mcp/client.ts`
- **Scope:** Upgrade HikariSub's MCP *client* (for user-added third-party MCP servers) to consume `type: "audio"`, `resource_link`, `structuredContent`, and `io.modelcontextprotocol/tasks` from external servers, and pass incoming audio/video blocks cleanly into multimodal provider turns.

---

## 9. Open Decisions for the Owner

Before implementing the `beta.9` cards above, five concrete product choices benefit from an owner decision (GPUI panel/thread UX decisions are tracked separately in [`docs/research/ai-panel-and-threads-redesign.md`](ai-panel-and-threads-redesign.md)):

1. **Default external MCP profile (`AI-B9-1`):** Ship `"progressive"` (~22 core tools + `search_tools`, ≤ 4,500 tokens) as the default for external MCP clients (with `?profile=full` opt-in for older clients), or keep `"full"` default and make `"progressive"` opt-in? *(Recommendation: `"progressive"` default — slashes context bloat by ~75% for Claude Code/Codex/Cursor/Antigravity/Zed while keeping every tool callable.)*
2. **Code Mode runtime (`AI-B9-3`):** Run `document_script` in a scrubbed ephemeral Bun `Worker` inside the existing OS-sandboxed sidecar (zero new Rust deps, fast, native TS/JS), or embed a pure-Rust JS engine (e.g., `boa_engine`) in `src/api/`? *(Recommendation: scrubbed Bun `Worker` inside the existing OS-sandboxed sidecar — zero binary-size bloat and full TypeScript ergonomics, with Rust still validating every emitted HA1 mutation.)*
3. **FFmpeg bundling vs. detection (`AI-B9-4`):** Detect user-installed `ffmpeg` on `PATH` / Settings (matching `mkvmerge` discovery, with a clear UI hint if missing), or bundle a static LGPL `ffmpeg` build alongside HikariSub? *(Recommendation: detect `PATH` + Settings path in `beta.9` to avoid 50+ MiB installer growth and codec licensing complexity; optional download button later like the AI sidecar runtime.)*
4. **GPT-6.3 Astra `video_read` default mode (`AI-B9-5`):** Default to `execution: "client"` (local-first via `media-helper` + live `libass`/`VSFilterMod`, zero video upload) with `execution: "server"` as an opt-in fallback? *(Recommendation: `execution: "client"` default — zero upload wait, zero 512 MB cap, works with live unsaved subtitle edits, and preserves local-first privacy.)*
5. **Swarm concurrency & cost guardrails (`AI-B9-6`):** Default cap of `6` actively running workers per swarm (unlimited sleeping `waiting` workers) and an explicit per-swarm budget prompt before launching a full-episode `episode-swarm`? *(Recommendation: yes — prevents runaway episode runs while keeping sleeping specialists free.)*
