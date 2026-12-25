# HikariSub AI Panel, Threads Management, and Swarm UI Redesign

> **Researched 2026-12-25** against `altqx/hikari` `origin/main` (`195753e475`, post-`v0.1.0-beta.8` with `#2690` retained dock caching landed), local Swarm pane specification (`swarm_pane/SKILL.md`), and primary-source documentation for Zed Agent Panel, Cursor Agent / Multi-Agent Windows, VS Code Copilot Chat/Agent Sessions, Claude Code, T3 Code Sidebar V2 / Orchestration V2, and MuseScore Studio 4 / Quiet visual language.
>
> **Scope:** UI/UX, layout architecture, thread persistence/indexing (`hikari-thread-store`), composer/context controls, subtitle-native rich artifacts, unified Swarm UI, GPUI retained-caching architecture (`#2690` compatible), accessibility/i18n, and PR-sized `v0.1.0-beta.9` issue cards. Composes cleanly with the companion `beta.9` AI Harness / MCP / Video-Audio / Code-Edit / Honya Swarm backend research.

---

## Executive Summary

HikariSub already ships an impressive AI foundation on `main`: a Rust/GPUI `AgentPanelView` (`src/ai-ui`), a dedicated `ReviewPanelView` and inline `ReviewStripView`, a crash-safe JSONL-journaled `ThreadStore` (`src/thread-store`), a Bun/TypeScript sidecar speaking an ACP-shaped JSON-RPC protocol (`src/ai-sidecar`), external harness hosting (Claude Code, Codex, ACP), web search with citation hover cards, and depth-1 sub-agent delegation (`src/ai/src/tasks.rs`).

Yet the **user-facing AI Panel and Threads surface leaves most of HikariSub's domain power hidden or cramped**:

| Dimension | Current State (`195753e475`) | Redesign Target (`v0.1.0-beta.9`) |
|---|---|---|
| **Panel Layout & Density** | Fixed single-column stack; opening Threads replaces timeline & hides composer; background uses `roles.field()` (inverted vs Quiet) | Dock-aware 3-tier adaptive layout: Narrow Sidebar (`320–479 px`), Wide Docked (`480–820 px` with collapsible Thread Rail), and Full/Floating AI Studio (`>= 820 px` or `CenterOverlay` 3-pane) on Quiet `roles.panel()` surface |
| **Threads Management** | Flat recency list (`This project` / day buckets); substring match on `title`/`files` only; no pin/archive/group/unread/fork; dead `set_restore_checkpoint` seam | `hikari-thread-store` v2 + background full-text index; project vs global toggle; status/mode/file filters; Pin, Episode Groups (auto-tuck when settled), Archive, Fork-from-any-turn, and 3-way Rewind wired to `AiReviewHub` |
| **Composer & Context** | `@` only attaches other open subtitle tabs; 3 slash commands; single-string `queued`; no capability badges or reasoning effort; no drag-drop/paste | Domain `@` mentions (`@lines`, `@selection`, `@style`, `@hss`, `@video`, `@frame`, `@audio`, `@glossary`, `@skill`, `@thread`); active context chips + segmented token budget bar + `/compact`; multi-item queue with `Steer now`; Mode vs Permission separation; Model + Effort picker with Vision/Video+Audio/Fast/Reasoning badges |
| **Timeline & Artifacts** | Unvirtualized `div()` re-rendered per 16 ms token; plain `StyledText` (no Markdown); ungrouped flat tool rows with `line_clamp(6)` raw JSON; pending approvals lost in scrollback | Virtualized `gpui::list` + isolated `StreamingTailView`; Markdown + collapsible Thinking + clickable `04:12.40` / `L142` pills; grouped tool runs & batch Code-Edit summary cards; inline before/after word-diff + rendered frame & burned clip preview; **Pinned Action Dock** above composer |
| **Multi-Agent / Swarm** | Depth-1 read-only child cards (`MAX_RUNNING_CHILDREN = 4`), no overview/board/QA timeline, Honya hidden in a tiny inline bar | Unified `[Thread | Overview | Board]` Swarm mode inside the AI Panel: Goal Banner, Role/Scene Work Groups Matrix (pause/steer/model-switch/kill), Honya Glossary/Bible drawer, **Visual QA Timeline** (frames & clips with `Jump`/`Approve`/`Request Fix`), and live `@mention` Board |
| **Performance (`#2690`)** | Full-panel `cx.notify()` on every streaming chunk & hover defeats `cached_panel_view` (`src/dock/src/chrome.rs:342-383`) | Sub-entity `.cached(...)` boundaries (`ThreadRailView`, `TimelineView`, `StreamingTailView`, `PinnedActionDockView`, `ComposerView`, `SwarmOverviewView`) so streaming/hover touches only the active leaf |

---

## 1. Deep Codebase Audit (Primary Sources)

### 1.1 Inventory of Current AI UI, Threads, Sidecar & Dock Architecture

| Layer | Files Audited | Current Responsibilities |
|---|---|---|
| **Agent Panel** | [`src/ai-ui/src/agent_panel.rs`](../../src/ai-ui/src/agent_panel.rs) (1,260 LOC), [`threads.rs`](../../src/ai-ui/src/agent_panel/threads.rs), [`timeline.rs`](../../src/ai-ui/src/agent_panel/timeline.rs), [`items.rs`](../../src/ai-ui/src/agent_panel/items.rs) (2,293 LOC), [`menus.rs`](../../src/ai-ui/src/agent_panel/menus.rs), [`popups.rs`](../../src/ai-ui/src/agent_panel/popups.rs), [`answer.rs`](../../src/ai-ui/src/agent_panel/answer.rs), [`sub_agent.rs`](../../src/ai-ui/src/agent_panel/sub_agent.rs), [`controller_events.rs`](../../src/ai-ui/src/agent_panel/controller_events.rs), [`component.rs`](../../src/ai-ui/src/agent_panel/component.rs) | Dock panel `Agent` (`DockPlacement::Right`, min `300x240`, sidebar-capable, floatable). Renders header, either threads list or timeline, compact offer, single queued strip, token/cost meter, and composer box with model/mode popups. |
| **Model Picker & Review UI** | [`src/ai-ui/src/model_picker.rs`](../../src/ai-ui/src/model_picker.rs), [`review_panel.rs`](../../src/ai-ui/src/review_panel.rs), [`review_strip.rs`](../../src/ai-ui/src/review_strip.rs), [`restore_dialog.rs`](../../src/ai-ui/src/restore_dialog.rs), [`translation_run.rs`](../../src/ai-ui/src/translation_run.rs) | Searchable QuickPick model selector; virtualized `ReviewPanelView` (`ListState`) for pending subtitle/file edits; word-level `ReviewStripView` above line editor; modal `RestoreCheckpointView`; minimal Honya inline progress strip. |
| **Thread Persistence** | [`src/thread-store/src/lib.rs`](../../src/thread-store/src/lib.rs) (957 LOC), [`src/ai/src/thread.rs`](../../src/ai/src/thread.rs) (382 LOC) | Background-worker store in `<user_dir>/ai/threads/`: `<id>.json` atomic snapshots, `<id>.journal.jsonl` crash-safe WAL, `index.json` (version 1) mtime/size-validated index, and 31-day `spend.json`. |
| **Agent Controller & Orchestration** | [`src/ai/src/agent_controller.rs`](../../src/ai/src/agent_controller.rs) (1,972 LOC), [`agent_threads.rs`](../../src/ai/src/agent_threads.rs) (4,981 LOC), [`tasks.rs`](../../src/ai/src/tasks.rs) (569 LOC), [`providers.rs`](../../src/ai/src/providers.rs), [`model_picker.rs`](../../src/ai/src/model_picker.rs) | Owns thread lifecycle, permissions (`Manual`/`Auto`/`Full`), cost caps, write-scoped depth-1 sub-agents (`MAX_RUNNING_CHILDREN = 4`), single-string message queue, and `select_line` via HA1. |
| **Sidecar Protocol & Loop** | [`src/ai-sidecar/src/protocol.ts`](../../src/ai-sidecar/src/protocol.ts) (489 LOC), [`src/ai-sidecar/src/agent/session.ts`](../../src/ai-sidecar/src/agent/session.ts) (594 LOC), [`src/ai-sidecar/src/providers/types.ts`](../../src/ai-sidecar/src/providers/types.ts) (216 LOC) | JSON-RPC over stdio (`kProtocolVersion = 1`, 64 max outstanding); 16 ms text chunking; 2-stage compaction; `SessionUpdate` union; `TranslateParams`/`TranslateProgressParams` for Honya. |
| **Dock & Theme Shell** | [`src/dock/src/chrome.rs`](../../src/dock/src/chrome.rs), [`sidebars.rs`](../../src/dock/src/sidebars.rs), [`workspace.rs`](../../src/dock/src/workspace.rs), [`src/theme/src/tokens.rs`](../../src/theme/src/tokens.rs), [`docs/ux/visual-language.md`](../ux/visual-language.md) | `cached_panel_view` wraps every docked/sidebar panel (`chrome.rs:342-383`); sidebars span `240..2000 px` (`sidebars.rs:24-26`); `DockWorkspace::center_overlay` (`workspace.rs:144-150`) can cover center docks between sidebars; Quiet tokens define 18 roles across 4 themes. |

### 1.2 Concrete UX & Architectural Bottlenecks ("What the Current Panel Leaves on the Table")

Every bottleneck below is verified directly from the current source:

1. **Strictly single-column layout with destructive view switching (`src/ai-ui/src/agent_panel.rs:820-908,1188`).**
   - `AgentPanelView::render` never inspects `self.anchors.panel.get().size.width` to adapt layout density—it only uses panel bounds for popup clamping (`menus.rs:76-78`, `model_picker.rs:412-425`).
   - Clicking the History button (`threads_list_open = true`) **replaces** the entire timeline and hides the composer (`agent_panel.rs:902-908,1188`), even when the panel is widened to `700 px` or floated on a second monitor. Users cannot scan active threads/badges while reading or steering a running agent.

2. **Visual hierarchy violates Quiet baseline (`src/ai-ui/src/agent_panel.rs:1166` vs `docs/ux/visual-language.md:36,53-56`).**
   - `AgentPanelView::render` paints its root surface with `bg(colour_to_rgba(roles.field()))` (`agent_panel.rs:1166`), whereas Quiet specifies panels sit on `roles.panel()` and recessed inputs sit on `roles.field()`. Because `card()` (`timeline.rs:95-124`) uses `roles.panel()` and `agentComposerBox` (`agent_panel.rs:1132`) uses `roles.field()`, cards invert against the background and the composer melts into the pane except for a 1 px hairline.
   - `items.rs` renders nested bordered boxes inside bordered cards (`diff_rows` at `items.rs:339-342`, `code_box` at `items.rs:433-436`, `render_tasks_item` child boxes at `items.rs:2103-2109`), producing card-inside-card clutter in narrow 320 px sidebars.

3. **Unvirtualized timeline + coarse `cx.notify()` defeats `#2690` retained panel caching (`src/ai-ui/src/agent_panel/timeline.rs:196-229`, `controller_events.rs:64-73`, `answer.rs:334`).**
   - Unlike `ReviewPanelView`, which uses GPUI's virtualized `ListState` (`review_panel.rs:148,255`), `render_timeline` builds a flat `div().overflow_y_scroll()` iterating through **every item in the thread** on every render.
   - `AgentSession` emits `agent_message_chunk` every `kChunkMs = 16` ms (`session.ts:36`), triggering `controller_events::follow` → `panel.refresh_model_picker(cx); cx.notify()` (`controller_events.rs:71-73`), which busts `cached_panel_view` (`src/dock/src/chrome.rs:342-383`) and rebuilds the header, entire timeline, meter, and composer 60 times per second! Even dragging a text selection or hovering a citation (`answer.rs:334,352`) re-renders the entire panel.

4. **Dead "Restore checkpoint" wiring in the Agent Panel (`src/ai-ui/src/agent_panel.rs:351`, `timeline.rs:288-304`).**
   - `AgentPanelView::set_restore_checkpoint` is defined at `agent_panel.rs:351` and checked in `render_user_item` (`timeline.rs:288-291`), but **zero callers invoke it anywhere in `src/app/`** (`src/app/src/main.rs:596` only registers `AgentPanelRegistration::new(agent_controller.clone())`). Meanwhile `open_restore_checkpoint` (`restore_dialog.rs:29`) works and is wired in `ReviewPanelView` (`review_panel.rs:676`). Users never see checkpoint restore links inside chat turns.

5. **Plain-text answers with no Markdown, no thinking/reasoning blocks, and no subtitle deep-links (`src/ai-ui/src/agent_panel/answer.rs:107-134`, `src/ai-sidecar/src/protocol.ts:238-252`).**
   - `answer_text` builds a flat `String` with citation chip spans (`answer.rs:107-134`) rendered by a single `StyledText` (`answer.rs:254`). Headings, bold/italic, tables, lists, and fenced ASS/Lua/HSS code blocks render as raw Markdown syntax with no copy button.
   - `SessionUpdate` (`protocol.ts:238-252`) and `Update` (`providers/types.ts:163-168`) have **no `thinking` / `reasoning` variant** (even though Gemini thought signatures exist on `ToolCall.signature` at `types.ts:47`), so reasoning models show an opaque silent pause until text begins.
   - Timestamps (`04:12.40`) and line numbers (`L142`) in assistant prose are dead text; only proposal diff rows call `controller.select_line(document, line)` (`items.rs:382`).

6. **Thread persistence and navigation lack modern inbox/search/branching (`src/thread-store/src/lib.rs:21-38`, `src/ai-ui/src/agent_panel.rs:371-386`, `threads.rs:73-239`).**
   - `ThreadIndexRow` (`thread-store/src/lib.rs:21-38`) stores only `id, title, renamed, created, updated, mode, model_provider, model_id, files, cost, cost_unknown, context_tokens, cap, project, task_json`. Missing: `pinned`, `archived`, `unread`, `group_id`, `kind` (Chat/Honya/Typeset/Swarm), `parent_id`/`forked_from_turn`, `turn_count`, and full-text search terms.
   - `filtered_threads` (`agent_panel.rs:371-386`) only performs an ASCII lowercase substring match on `title` and `files`—searching for a character name, sign text, error message, or tool call finds nothing.
   - Grouping in `threads.rs:22-39` is hardcoded to `Project` / `Today` / `Yesterday` / `YYYY-MM-DD`, with no filter pills (`Running`, `Needs approval`, `Pinned`, `Archived`, `Honya`, `Swarm`), no episode folders, and no thread forking (`menus.rs:260-275` only has Rename, Export, Compact, New from summary, Delete).

7. **Starved composer context (`@` / `/`), single-item queue, and blind model picker (`src/ai-ui/src/agent_panel/menus.rs:89-169`, `timeline.rs:643-695`, `src/ai-ui/src/model_picker.rs`).**
   - Typing `@` (`agent_panel.rs:402-406`, `menus.rs:89-125`) ONLY lists *other open subtitle tabs* (`controller.attachable()` at `agent_controller.rs:1022-1033`). You cannot `@`-mention selected lines, line ranges, a Style, an `.hss`/node-effect graph, the current video frame, a video clip range, an audio slice, a Honya glossary, a Skill, or a prior thread.
   - Typing `/` (`menus.rs:150-169`) offers only 3 commands: `/compact`, `/new`, `/mode`.
   - `OpenThreadView.queued` (`agent_controller.rs:153`, `timeline.rs:643-695`) holds a single `String`, preventing multi-step follow-up queues.
   - `ModelPickerView` (`model_picker.rs:297-370`) never displays `Model.capabilities` (`tools`, `vision`, `video` in `providers.rs:95-100`), has no `audio`/reasoning capability flags, and offers no reasoning-effort selector.
   - `Part` (`providers/types.ts:24-29`) supports only `text` and `image` (no raw `video` or `audio` clip parts), and `AgentPanelView` has zero drag-drop or clipboard-image paste handlers.

8. **Noisy ungrouped tool rows, weak diff previews, and buried approvals (`src/ai-ui/src/agent_panel/items.rs:288-388,463-563,623-1120`).**
   - Every tool call renders as its own timeline row (`items.rs:463-563`) with raw JSON dumped into a 6-line clamped `mono_box` (`items.rs:208-219`). Twenty consecutive `read_lines` / `get_frame` calls flood the scrollback.
   - Pending `proposal`, `ask`, `script`, `install`, and `estimate` cards sit inline in the scrollable timeline (`timeline.rs:208-221`). If the user scrolls up to verify context, the approval prompt disappears off-screen.
   - `diff_rows` (`items.rs:288-388`) shows whole-line red strikethrough + green text instead of word-level diff (despite `word_diff_runs` already existing in `src/ai-ui/src/review_strip.rs:28-50`), and provides no rendered subtitle frame preview or burned preview clip player.

9. **Domain capabilities (Honya, Typesetting, `.hss`, Swarms) are invisible or crippled in the panel (`src/ai-ui/src/translation_run.rs`, `sub_agent.rs`, `items.rs:2009-2189`).**
   - Honya translation (`protocol.ts:259-287`) only surfaces as a 30 px inline bar (`TranslationRunView`, `translation_run.rs:85-120`)—no Agent Panel thread view, no chunk-by-chunk translator/audit/reviewer feed, and no Glossary/Character Bible drawer.
   - Sub-agents (`sub_agent.rs`, `items.rs:2009-2189`, `tasks.rs:7`) are hard-capped at 4 depth-1 read-only child threads (`agent-sub-agent-of-read-only`). There is no Swarm Overview (goal, work-group matrix, per-worker pause/steer/model-switch/kill), no Shared `@mention` Board, and no Visual QA Timeline for reviewing typesetted frames/clips.

---

## 2. Primary-Source UX & Architecture Research

### 2.1 Cross-Product Pattern Matrix

| Product (Primary Source) | Panel & Adaptive Layout | Threads Management & Checkpoints | Composer, Context & Modes | Tool Calls, Diffs & Multi-Agent |
|---|---|---|---|---|
| **Zed Agent Panel** ([Agent Panel](https://zed.dev/docs/ai/agent-panel), [Profiles](https://zed.dev/docs/ai/agent-profiles), [Tools](https://zed.dev/docs/ai/tools), [Skills](https://zed.dev/docs/ai/skills)) | Dockable right panel + collapsible **Threads Sidebar** (`ctrl-alt-j`) grouping concurrent threads by workspace; Follow Mode tracks agent viewport | Instant search (`ctrl-f`), **New From Summary**, auto-compaction at 90% + `/compact`, **Restore Checkpoint** per turn, message queue with **Steer** / **Send Now** / Clear | Rich `@`-mentions (files, dirs, symbols, threads, skills, diagnostics, branch diffs, URLs), images; **Profiles** (Write/Ask/Minimal) cleanly separated from **Permissions** | Grouped collapsible tool calls; multibuffer **Review Changes** with per-hunk Keep/Undo; `spawn_agent` depth-1 sub-agents with disjoint write sets |
| **Cursor Agent / 2.0 Agents Window** ([Agent Overview](https://cursor.com/docs/agent/overview), [Modes](https://cursor.com/docs/agent/modes), [Changelog](https://cursor.com/changelog)) | Dedicated **Agents Sidebar** alongside editor; scales from side pane to full multi-agent command center | Up to 8 parallel local/cloud threads with live status badges; worktree isolation; automatic **Checkpoints** with one-click Restore; editable/reorderable **Message Queue** + mid-flight steering | **Plan Mode** (`Shift+Tab`) researches, asks clarifying questions, produces editable plan before execution; `@` context chips; model + thinking toggle | Unified multi-file **Diff Review** interface auditing edits + command outputs + side effects; post-run "Find Issues" review |
| **VS Code Copilot Chat & Agent Sessions** ([Chat Sessions](https://code.visualstudio.com/docs/copilot/chat/chat-sessions), [Review Edits](https://code.visualstudio.com/docs/copilot/chat/review-code-edits), [Custom Agents](https://code.visualstudio.com/docs/copilot/customization/custom-agents)) | Chat view with top sessions switcher + full left-sidebar **Agents Window** for multi-workspace sessions | Pin multi-day tasks, Active / Done / Archived buckets, **Restore Checkpoint** (rewinds files + chat, with Redo), **Fork Conversation** (`/fork` or turn button) to branch alternate approaches | `#` tool/context picker; **Working Set** pinned directly above composer showing edited files + Keep/Undo; `.agent.md` custom agents with handoff buttons | Edits applied immediately with pending Keep/Undo hunks; virtual tool grouping past 128-tool cap; session-scoped approval grants |
| **Claude Code** ([Checkpointing](https://code.claude.com/docs/en/checkpointing), [Subagents](https://code.claude.com/docs/en/sub-agents), [IDE Panel](https://code.claude.com/docs/en/vs-code)) | Terminal + native IDE sidebar panel with real-time inline diff tracking | Automatic per-turn checkpoints (100 retained); `/rewind` (`Esc Esc`) offers **3 distinct scopes**: restore code+chat, restore chat only, restore code only, plus *Summarize from here* | Configurable **Effort Levels** (`low`, `medium`, `high`, `xhigh`, `max`) per session and per subagent; `SKILL.md` progressive disclosure | Isolated-context subagents returning only final summary; extended thinking collapsible block; background async execution |
| **T3 Code** ([`pingdotgg/t3code`](https://github.com/pingdotgg/t3code), `docs/research/multi-agent-orchestration.md`) | Unified inbox-style **Sidebar V2** + main conversation + diff/preview inspector | **Inbox states** (Active / Snoozed / Settled), **Pinning**, custom **Groups** (span projects, auto-tuck when all members settle, resurface on activity), per-turn vs full-branch diff scopes | Cross-provider `delegate_task` with explicit capability probing; mode capping (`child <= parent`); `user_input` routed cleanly, approvals strictly human-only | App-owned child threads projected both as inline parent timeline cards and navigable child threads; durable `subagent_result` transfers |
| **Antigravity `$swarm` UI** (`swarm_pane/SKILL.md`) | Two first-class Swarm views: **Overview** (replaces narrator) + **Shared Board** | Structured `plan.json` (`goal.title` + `goal.line`, `tasks` map, 1–6 outcome-based `threads` work groups—never grouped by raw agent) | Workers start fresh with explicit ownership brief (or fork); `@mention` routing on public board | **Screenshot Timeline** (`Screenshot: <path> \| <caption <= 10 words>`) for visual verification; live roster with `working`/`waiting`/`stopped`/`killed` states & in-place `model` switching |
| **MuseScore Studio 4 / Quiet** (`docs/ux/visual-language.md`, `docs/research/musescore-shell.md`) | Flat `panel` surfaces, 1 px `line` splits, 0 px gutters, 30 px headers, 24 px controls, 4 px radius; icons-only collapse at narrow widths | Transaction-backed live preview; clean 12 px / 14 px type scale; strict High-Contrast border-ring fallback (`tint_fill`) | Single-row compact controls; `ExpandableBlank` disclosure sections; keyboard-first F6 region cycling | No noisy shadows or nested cards; chrome steps back so creative canvas (Video + Audio + Grid) owns the screen |

### 2.2 Key Synthesis Principles for HikariSub

1. **Subtitle-First, Not Code-IDE Clone:** Code IDEs optimize for file trees and git worktrees; HikariSub optimizes for **timecodes, Lines, ASS styles, `.hss` node graphs, rendered video frames, audio waveforms, and bilingual Honya bibles**. Every generic pattern (Working Set, Diff Review, Checkpoints, Screenshot Timeline, Groups) must map directly onto HikariSub primitives (`DocumentId`, `LineId`, `ms` playhead, `AiReviewHub` undo transactions, libass/VSFilterMod renders, episode folders).
2. **Quiet Chrome Discipline:** Never stack cards inside cards. Use `roles.panel()` as the panel body, `roles.line()` 1 px dividers between sections/turns, `roles.raised()` for compact chips/pills/tool strips, and `roles.field()` strictly for editable inputs and code/ASS blocks. Reserve `roles.accent()`, `roles.warning()`, and `roles.danger()` for actionable state.
3. **Separate *Workflow Mode* from *Permission Policy*:** Zed and VS Code separate *what the agent is trying to do* (Ask / Edit / Plan / Honya / Swarm) from *what requires confirmation* (Manual / Auto / Full access). Conflating them today forces users to stay in one generic chat loop.
4. **Never Bury Decisions in Scrollback:** Borrow VS Code's above-composer Working Set slot and turn it into HikariSub's **Pinned Action Dock**: pending proposals, permission asks, Lua/script approvals, plugin installs, bulk estimates, and `ask_user` prompts stay anchored right above the composer until resolved.
5. **Swarm Overview Replaces Narrator Noise:** Borrow Antigravity's `swarm_pane` insight: when 3–8 specialist agents collaborate on an episode (Translation, TLC, Typesetting, Timing, QC, Mux), a linear chat transcript becomes unreadable. Grouping by **outcome/scene** with a **Visual QA Timeline** of rendered frames and burned clips makes multi-agent production inspectable at a glance.

---

## 3. Panel Layout & Adaptive Density (Dock-Aware)

`AgentPanelView` runs inside `DockWorkspace` (`src/dock/src/workspace.rs`) as a right sidebar (`SIDEBAR_MIN_WIDTH = 240 px`, `SIDEBAR_DEFAULT_WIDTH = 320 px`, `SIDEBAR_MAX_WIDTH = 2000 px`), a docked center/split pane, a floating window (`FloatingHost`), or an expandable **AI Studio** workspace overlay (`DockWorkspace::center_overlay`, `workspace.rs:144-150`).

### 3.1 Three Responsive Breakpoints

Compute a `PanelDensity` enum from the panel's measured width (`anchors.panel.get().size.width`, updated once on resize without triggering spurious layout loops):

| Density Tier | Width Range | Layout Structure | Thread Navigation | Context / Review / Bible |
|---|---|---|---|---|
| **Compact (Narrow Sidebar)** | `< 480 px` (default `320–420 px`) | Single column: Header → Sticky Active/Swarm Bar → Timeline → Pinned Action Dock → Composer | Slide-over **Threads Drawer** (overlays timeline on `Ctrl+Shift+H` or header button, preserves composer visibility optionally or closes cleanly on `Esc`) | Inline collapsible chips & popovers; Review link opens `Review` panel or expands inline card |
| **Split (Wide Docked)** | `480 – 839 px` | Two columns: collapsible **Thread Rail** (`200–240 px`, toggled with `Ctrl+\`, default open at `>= 620 px`) \| Main Stage (Timeline or Swarm) | Persistent side rail with search, filter pills, Pinned, Episode Groups, and live running/needs-you dots | Inline expandable diffs/frame previews + popover drawers for Honya Bible / Context Budget |
| **Studio (Floating / Full-Workspace)** | `>= 840 px` (or **Expand to AI Studio** via `DockWorkspace::center_overlay` / floating window) | Three columns: **Thread Rail** (`220–260 px`) \| **Main Stage** (Conversation or Swarm Overview/Board) \| collapsible **Inspector Drawer** (`260–340 px`: Pending Changes / Frame QA / Honya Bible / Active Context) | Persistent full inbox with episode folders, status counts, and multi-thread keyboard nav | Side-by-side live inspection without leaving the conversation or covering Video/Audio when floated on monitor 2 |

### 3.2 ASCII Wireframes

#### A. Compact — Narrow Right Sidebar (`340 px`)
```text
┌─ Agent (340 px) ──────────────────────────────────────┐
│ [≡2] Ep 04: OP Sign & TLC         [⊞] [⋯] [+] [⤢] │  30px header (2=needs-you badge, ⊞=Studio)
├───────────────────────────────────────────────────────┤
│ ◉ Swarm · 3/5 running · 42k/200k · $0.48   [Overview] │  26px sticky task & budget strip
├───────────────────────────────────────────────────────┤
│  ┌─────────────────────────────────────────────────┐  │
│  │ Fix the billboard sign at 04:12.40 and match    │  │  User turn (right-aligned subtle raised)
│  │ the Japanese font perspective.                  │  │
│  └─────────────────────────────────────────────────┘  │
│                      14:22 · [↺ Rewind] [⑂ Fork]      │  Quiet hover/focus action links
│                                                       │
│  ▸ Thought for 3.2s                                   │  Collapsible reasoning disclosure
│  ▸ Read 12 lines · Captured 2 frames · 1.1s           │  Collapsed tool-run group (expandable)
│                                                       │
│  Matched the neon billboard using `quadToTransform`   │  Markdown prose + clickable domain pills
│  at [▶ 04:12.40] on [L142] (style `Sign-Neon`).       │
│                                                       │
│  ┌─ Edited 1 line · L142 (+4 tags) ────── [Keep][↩]─┐ │  Domain-native diff + visual preview card
│  │ - {\pos(960,540)}OPEN 24H                        │ │  Word-level diff (`word_diff_runs`)
│  │ + {\pos(812,304)\fax-0.18\frz-6.4}OPEN 24H       │ │
│  │ ┌────────────────────┐  [Before|After|Split]     │ │  Inline rendered libass frame crop
│  │ │ [Rendered Frame]   │  [▶ 2.4s Burned Clip]     │ │  Click to scrub / inspect in Video
│  │ └────────────────────┘                           │ │
│  └──────────────────────────────────────────────────┘ │
├═══════════════════════════════════════════════════════┤
│ ⚠ Pending Approval (1) · Run Lua script `retime.lua`  │  PINNED ACTION DOCK (never buried!)
│   Affects ep04.ass (148 lines) · [View 24 lines ▾]    │
│   [ Run once ]  [ Decline ]  [ Tell agent instead ]   │
├───────────────────────────────────────────────────────┤
│ ↳ Queued (1): "Now check L180-220 CPS"  [Steer][✎][×] │  Multi-item queue strip
├───────────────────────────────────────────────────────┤
│ ┌───────────────────────────────────────────────────┐ │  Composer box (`roles.field()`)
│ │ [ep04.ass] [@sel L142] [@frame 04:12]  [▓▓▓░ 21%] │ │  Context chips + mini token bar
│ │ Ask, @ to add context, / for commands...          │ │
│ │                                                   │ │
│ │ [@] [Edit ▾] [Claude Sonnet 4.6 · High ▾]  [Auto▾]│ │  Workflow Mode | Model+Effort | Policy
│ │                                           [ Send ]│ │  (or [■ Stop] while running)
│ └───────────────────────────────────────────────────┘ │
└───────────────────────────────────────────────────────┘
```

#### B. Split — Wide Docked Pane (`680 px`) with Collapsible Thread Rail
```text
┌─ Agent (680 px) ──────────────────────────────────────────────────────────────────────┐
│ [◧] Threads            │ Ep 04: OP Sign & TLC       [Thread|Overview|Board] [⋯][+][⤢] │
├────────────────────────┼──────────────────────────────────────────────────────────────┤
│ [⌕ Search threads... ] │ ◉ 42k / 200k tokens (21%) · $0.48 / $2.00     [/compact]     │
│ [Project|All] [●][⚠][★]├──────────────────────────────────────────────────────────────┤
│                        │                                                              │
│ PINNED                 │  [User Turn] Retime lines 120–268 to match audio onsets      │
│ ★ Ep 04 Master Swarm   │  and run Honya TLC on the new dialogue.     [↺ Rewind][⑂Fork]│
│   ● 3 running · $1.12  │                                                              │
│                        │  ▸ Thought for 4.8s                                          │
│ ▾ Episode 04 (3)       │  ┌─ Batch Edit · 148 lines via script (+2 styles) ─────────┐ │
│ ▸● OP Sign & TLC       │  │ `hss-onset-snap` · ep04.ass · [View Diff] [View Script] │ │
│    ep04.ass · Sonnet   │  │ [ Keep All (148) ]  [ ↩ Atomic Undo ]  [ Open Review ]  │ │
│   ⚠ Karaoke FX Pass    │  └─────────────────────────────────────────────────────────┘ │
│    Needs approval      │                                                              │
│   ✓ Timing & Snapping  │  Updated lines [L120–L268] ([▶ 08:14.20]–[▶ 12:40.00]).      │
│    ep04.ass · $0.14    │  3 lines flagged Unconfirmed for CPS > 22: [L144] [L209].    │
│                        │                                                              │
│ ▾ Episode 03 (2) [tuck]│ ════════════════════════════════════════════════════════════ │
│                        │ ⚠ Pending (2): 1/2 Allow MCP `font-finder.search` [Allow][×] │
│ ▸ Archived (14)        ├──────────────────────────────────────────────────────────────┤
│                        │ ┌──────────────────────────────────────────────────────────┐ │
│                        │ │ [ep04.ass] [@lines 120-268] [@glossary]     [▓▓▓░ 21%]   │ │
│                        │ │ Type follow-up (Enter = Queue, Ctrl+Enter = Steer)...    │ │
│                        │ │ [@] [Edit ▾] [Sonnet 4.6 👁🎬⚡ · Med ▾] [Auto ▾] [Send] │ │
│                        │ └──────────────────────────────────────────────────────────┘ │
└────────────────────────┴──────────────────────────────────────────────────────────────┘
```

#### C. Integrated Swarm View — Overview Sub-View (`680–1100 px`, adapts vertically at `340 px`)
```text
┌─ Agent · Ep 04 Production Swarm ── [Thread | ● Overview | Board (12)] ── [Bible] [■] ─┐
│ GOAL: Translate, typeset, and QC Episode 04 (00:00–24:10)                             │
│ Translate dialogue with Honya bible, match 14 signs, snap timing, pass QC.            │
│ Progress: [▓▓▓▓▓▓▓▓░░░░] 68%  ·  4 active / 6 workers  ·  $1.42 / $5.00  ·  12m 18s  │
├─────────────────────────────────────────────────────────┬─────────────────────────────┤
│ WORK GROUPS (Outcome-Grouped, per swarm_pane)           │ HONYA BIBLE & GLOSSARY      │
│                                                         │ [Glossary] [Chars] [Notes]  │
│ ▾ Dialogue Translation & TLC (L1–340)          [2 done] │ ┌─────────────────────────┐ │
│   ● tl-act1    Claude Sonnet · ep04 L1-170    ✓ Done    │ │ 🔒 魔王 → Demon King    │ │
│   ● tl-act2    Claude Sonnet · ep04 L171-340  ● 82%     │ │ 🔒 勇者 → Hero          │ │
│     [⏸] [Steer] [Model ▾] [×]                           │ │ ⚠ 結界: Barrier vs Ward │ │
│   ○ tlc-1      GPT-5.4 · ep04 L1-340          ⏳ Wait   │ │   [Lock "Barrier"]      │ │
│                                                         │ ├─────────────────────────┤ │
│ ▾ Typesetting & Signs (14 signs)             [1 needs!] │ │ Frieren · 1st: I/watashi│ │
│   ⚠ ts-signs   Gemini 2.5 Pro 🎬 · 14 signs   ⚠ Needs   │ │ Fern · polite desu/masu │ │
│     "Approve font install `NotoSansJP-Bold`?" [Review]  │ └─────────────────────────┘ │
│   ● ts-op      Claude Opus 👁 · OP/ED .hss    ● Working │                             │
│     [⏸] [Steer] [Model ▾] [×]                           │                             │
│                                                         │                             │
│ ▾ Timing & QC                                 [Pending] │                             │
│   ○ qc-pass    Claude Haiku ⚡ · Full script  ○ Idle    │                             │
├─────────────────────────────────────────────────────────┴─────────────────────────────┤
│ VISUAL QA TIMELINE (Rendered Frames & Burned Preview Clips)             [All|Pending] │
│ ┌──────────────────┐ ┌──────────────────┐ ┌──────────────────┐ ┌──────────────────┐  │
│ │ [Frame 04:12.40] │ │ [▶ 2.4s Clip]    │ │ [Frame 11:08.12] │ │ [Frame 19:44.04] │  │
│ │ L142 Neon sign   │ │ L210 Moving pan  │ │ L301 Phone text  │ │ L412 Ending card │  │
│ │ ts-signs · ✓ OK  │ │ ts-op · Pending  │ │ ts-signs · Fix!  │ │ ts-op · Pending  │  │
│ │ [Jump] [✓] [Fix] │ │ [Jump] [✓] [Fix] │ │ [Jump] [✓] [Fix] │ │ [Jump] [✓] [Fix] │  │
│ └──────────────────┘ └──────────────────┘ └──────────────────┘ └──────────────────┘  │
└───────────────────────────────────────────────────────────────────────────────────────┘
```

#### D. Integrated Swarm View — Shared Board Sub-View
```text
┌─ Agent · Ep 04 Production Swarm ── [Thread | Overview | ● Board (12)] ── [Filter ▾] ──┐
│ 14:18  coordinator → @tl-act1 @tl-act2                                                │
│        Translate ep04.ass using locked Honya glossary. Keep CPS <= 20.                │
│ 14:20  tl-act1 → @coordinator @tlc-1                                                  │
│        Finished L1–170 (142 approved, 3 Unconfirmed: [L44] [L98] [L151]).             │
│        Proposed glossary term `結界 → Barrier` (1 conflict flagged in Bible).         │
│ 14:21  ts-signs → @coordinator                                                        │
│        Rendered billboard sign at [▶ 04:12.40] [L142] · [Thumbnail ↗ Jump]            │
│ 14:22  you → @ts-signs                                                                │
│        Shift [L142] 4px higher and soften border blur from 2.0 to 1.4.                │
│ 14:22  ts-signs (working...)                                                          │
│        Re-solving perspective quad with `\blur1.4` and rendering verification crop... │
├───────────────────────────────────────────────────────────────────────────────────────┤
│ [@ts-signs ▾] Message the board or @mention a worker...                     [ Send ]  │
└───────────────────────────────────────────────────────────────────────────────────────┘
```

---

## 4. Threads Management & `hikari-thread-store` v2 Architecture

### 4.1 Schema Evolution (`src/thread-store/src/lib.rs` & `src/ai/src/thread.rs`)

Preserve **100% backward compatibility** with existing `version: 1` thread snapshots (`<id>.json`) and `.journal.jsonl` files (`thread-store/src/lib.rs:200-346`) via `#[serde(default)]` defaults while advancing newly written indices and snapshots to `version: 2`.

```rust
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ThreadKind {
    #[default]
    Chat,
    Honya,
    Typeset,
    Swarm,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ThreadAttention {
    #[default]
    Idle,
    Running,
    NeedsApproval,
    CapReached,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadIndexRow {
    // Existing v1 fields (kept verbatim for wire/migration compatibility)
    pub id: String,
    pub title: String,
    pub renamed: bool,
    pub created: i64,
    pub updated: i64,
    pub mode: String,
    pub model_provider: String,
    pub model_id: String,
    pub files: Vec<String>,
    pub cost: f64,
    pub cost_unknown: bool,
    pub context_tokens: i64,
    pub cap: f64,
    pub project: String,
    pub task_json: String,

    // New v2 fields (all #[serde(default)])
    #[serde(default)]
    pub kind: ThreadKind,
    #[serde(default)]
    pub workflow_mode: String, // "ask" | "edit" | "plan" | "honya" | "swarm"
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub archived: bool,
    #[serde(default)]
    pub unread: bool,
    #[serde(default)]
    pub group_id: String, // e.g., episode group or user folder
    #[serde(default)]
    pub parent_id: String, // set for forks and sub-agents
    #[serde(default)]
    pub forked_from_turn: Option<u64>,
    #[serde(default)]
    pub turn_count: u32,
    #[serde(default)]
    pub preview: String, // first ~120 chars of last assistant/user message
    #[serde(default)]
    pub swarm_workers: u16, // >0 if thread has swarm roster
}
```

### 4.2 Groups, Inbox Ergonomics, and Project vs Global Scoping

Inspired by T3 Code Sidebar V2 and VS Code Agent Sessions:
- **Scope toggle:** `This Project` (default when a project folder or episode file is open) vs `All Threads` (global across shows), persisted per workspace.
- **Episode & Custom Groups (`groups.json` in `<user_dir>/ai/threads/`):**
  ```rust
  #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
  #[serde(rename_all = "camelCase")]
  pub struct ThreadGroup {
      pub id: String,
      pub title: String,
      pub project: String,          // empty = cross-project group
      pub linked_episode: String,   // optional normalized basename (e.g. "ep04.ass")
      pub collapsed: bool,
      pub sort_order: i32,
  }
  ```
  - Auto-group threads linked to the same episode/document (`ep04.ass`) into a collapsible episode group when `>= 2` threads share it (user can rename/ungroup or create custom groups).
  - **Auto-tuck settled groups** (from T3 Code): when all member threads in a group are archived/settled, the group tucks under `Archived`; reopening or receiving new activity resurfaces it automatically.
- **Instant Filter Pills:**
  - Status: `Running` (pulsing `roles.accent()` dot), `Needs Approval` (`roles.warning()` badge — also mirrored onto the dock sidebar icon count badge via `src/dock/src/sidebars.rs:40-62`!), `Unread`, `Pinned`, `Archived`.
  - Kind: `All`, `Chat`, `Honya`, `Typeset`, `Swarm`.
  - Linked file quick-filter (click an open tab's filename to show only threads touching that file).

### 4.3 Background Full-Text Search Index (`hikari-thread-store`)

Replacing the current in-memory `title`/`files` substring scan (`agent_panel.rs:371-386`):
- Maintain a compact **inverted token index** (`fts.json` or binary posting list `fts.idx`) owned exclusively by `ThreadStore`'s existing background worker thread (`src/thread-store/src/lib.rs:413-485`)—zero SQLite dependency needed, passing `cargo-deny` cleanly.
- On `SaveSnapshot` or `AppendJournal`, extract normalized lowercase tokens (Unicode-aware, supporting CJK/Thai/Japanese bigrams for subtitle dialogue and glossary terms!) from `title`, `files`, user/assistant message text, tool names, script names, and Honya glossary terms.
- Expose `ThreadStore::search(&self, query: &str, filter: ThreadFilter) -> Vec<ThreadSearchHit>` returning matching thread IDs ranked by `(title_match > recent_match > body_match)` plus a matching snippet (`matched_excerpt`, `turn_index`) so clicking a search hit jumps directly to the matching turn in the timeline!

### 4.4 Forking from Any Turn & Rewind / Checkpoint Restore

1. **Fork Thread from Turn `N` (`AgentThreads::fork_from_turn(thread_id, turn_id)`):**
   - Clones `AgentThread` up to and including turn `N` (`history` truncated to the assistant message ending turn `N`, `items` truncated to the turn boundary, `parent_id = source_id`, `forked_from_turn = Some(turn_id)`, `title = "<title> (branch)"`, fresh `id` and `cacheKey` so provider prompt caching stays valid while sharing the prefix!).
   - Enables subtitle editors to test two translation registers (e.g. literal vs localized) or two typesetting approaches (`\clip` mask vs vector drawing) from the exact same context without losing either branch.
   - Visually displays a quiet lineage pill in the header (`⑂ Branched from Ep 04 · Turn 3`, clickable to jump back to parent).

2. **Rewind & Checkpoint Restore (Fixing the Dead Seam + Claude Code 3-Scope Rewind):**
   - **Immediate bug fix:** Wire `AgentPanelView::set_restore_checkpoint` (`agent_panel.rs:351`) in `AgentPanelRegistration::build_entry` (`agent_panel.rs:182-191`) directly to `crate::restore_dialog::open_restore_checkpoint(turn as u64, cx)`.
   - **Upgrade `RestoreCheckpointView` (`src/ai-ui/src/restore_dialog.rs`)** with Claude Code's 3-way scope radio group:
     1. **Restore subtitles & conversation** (default): rolls back `AiReviewHub` turn changes (preserving the user's own later edits unless checked, already supported by `also_my_edits` at `restore_dialog.rs:120-131`!) AND truncates thread history back to turn `N`, populating the composer with turn `N`'s prompt for instant editing.
     2. **Restore subtitles only**: rolls back document edits via `AiReviewHub::restore` while keeping the conversation transcript intact (so the user can tell the agent why it failed).
     3. **Fork conversation from here**: keeps current document intact and opens a branched thread at turn `N` (also offers *Summarize up to here* via `new_thread_from_summary`).
   - Bind double-`Esc` on an empty composer (Claude Code pattern) to open the quick turn-rewind picker for the current thread.

### 4.5 Multi-Item Follow-up Queue & Mid-Turn Steering

Upgrade `OpenThreadView.queued: String` (`agent_controller.rs:153`) and `Inner.queued: HashMap<String, String>` (`agent_threads.rs:249`) to `Vec<QueuedMessage>` (`{ id: u64, text: String, attachments: Vec<ContextAttachment>, created_ms: i64 }`):
- While a turn is running:
  - `Enter` appends to the **Queue** (runs sequentially after current turn finishes, showing count & collapsible list above composer).
  - `Ctrl+Enter` (or clicking `Steer now` on any queued item) invokes `_hikari/session.steer` (`protocol.ts:44`), injecting the prompt at the agent's next tool boundary (`session.ts:207-212`).
  - Each queued item supports inline **Steer now**, **Move up/down**, **Edit** (pulls back into composer), and **Remove** (`×`), plus `/clear-queue`.

---

## 5. Rich Composer, Context Control, Modes & Multimodal Model Picker

### 5.1 First-Class `@` Context Mentions & `/` Slash Commands

Replace the tab-only `@` menu (`menus.rs:89-125`) with a searchable, categorized **Mention Popover** anchored above the composer (`@` anywhere in text, or clicking the `@` button):

| Mention Token | Resolution & Payload Sent to Sidecar / Tools | Token-Budget Behavior |
|---|---|---|
| `@lines 120-180` | Stable `LineId` slice from active Document (`Start`, `End`, `Style`, `Actor`, `Text`, `Original`) | Exact line count + estimated tokens shown in chip tooltip |
| `@selection` | Live Grid selection snapshot at send time (`L142–L156`) | Updates dynamically until send |
| `@style Sign-Title` | Full ASS `[V4+ Styles]` definition + font metrics + count of lines using it | Compact (~120 tokens) |
| `@hss` / `@node-effect` | Active `.hss` file or selected node-effect graph JSON/parameters | Structured summary + full node graph |
| `@frame` / `@frame 04:12.40` | Current video frame (or specified timestamp) via `snapshotImage` with toggle `[With subs | Clean | Both]` + optional crop | Shows exact resolution & estimated vision tokens (e.g. `512×512 · ~360 tok`) |
| `@video 01:12-01:24` | Video+audio clip segment (extracted via FFMS2/media helper for native video models like Gemini, or keyframe filmstrip fallback for vision-only models) | Warns if selected model lacks `Video` capability; offers one-click fallback to keyframes |
| `@audio 01:12-01:24` | Audio slice + onset/energy summary (`vocal_onsets`) for timing/karaoke models | Auto-adapts to model's `audio` capability |
| `@glossary` / `@bible` | Active project's Honya `GLOSSARY.md` + `CHARACTERS.md` + `STYLE.md` (scoped or full) | Shows locked term count |
| `@skill <name>` | Activates a bundled or user `SKILL.md` (`ass-typesetting`, `honya-translation`, `karaoke-templater`, `hikari-lua-automation`) | Progressive disclosure (body loaded on activation) |
| `@thread <title>` | Compact summary reference to a prior thread (Zed pattern) | Injects summary only (~500–1500 tokens) |
| `@tab <file.ass>` | Existing multi-tab document attachment (`controller.attachable()`) | Preserved & unified into the same chip model |

**Drag-Drop & Clipboard Paste into Composer:**
- Paste/drop PNG/JPEG/WebP images → attaches as `@image` chip with inline 24×24 thumbnail preview.
- Drop `.ass` / `.hss` / `.lua` / `.mkv` / `.mp4` files or drag selected Grid rows directly into the composer → converts into `@tab`, `@hss`, `@video`, or `@lines` chips automatically.

**Expanded `/` Slash Commands (`menus.rs:150-169`):**
- `/compact [instruction]` — compact conversation now
- `/new` — start fresh thread
- `/fork` — branch current thread from latest turn
- `/rewind` — open 3-scope checkpoint rewind picker
- `/mode <ask|edit|plan|honya|swarm>` — switch workflow mode
- `/honya` — launch structured Honya translation wizard/thread
- `/swarm` — start a multi-agent Swarm with goal + role preset
- `/skill <name>` — activate an installed skill
- `/clear-queue` — clear pending follow-up queue

### 5.2 Active Context Chips & Segmented Token Budget Bar

Right inside the top strip of the composer (or right inspector drawer in Studio mode):
- Show active document chip (`ep04.ass`) + removable `@` attachment chips (folding beyond 4 chips into `+N more` popover instead of hiding at 3).
- Show a compact **Context Budget Bar** (`42k / 200k · 21%`) with hover tooltip breaking down: *System & Tools* | *Attached Context (`@`)* | *Conversation History* | *Cached Prefix*.
- At `>= 80%` fill, highlight in `roles.warning()` and expose a one-click **`Compact`** icon button directly on the bar (not waiting until `>= 97%` as `render_compact_offer` currently does at `timeline.rs:568`).

### 5.3 Workflow Mode Switcher vs Permission Policy

Decouple the two axes cleanly in the composer toolbar (keeping both accessible via compact 24 px `chooser_button`s):

1. **Workflow Mode (`Ask` | `Edit` | `Plan` | `Honya` | `Swarm`):**
   - **Ask:** Read-only tools only (`read_lines`, `get_frame`, `get_state`, web search). Never mutates documents.
   - **Edit (default):** Full subtitle, style, `.hss`, timing, and visual typesetting tools.
   - **Plan (`Shift+Tab` shortcut, Cursor pattern):** Researches document/video, asks clarifying questions via pinned `ask_user` card, and outputs an editable plan card with an **`Execute Plan`** handoff button that switches to `Edit` or `Swarm`.
   - **Honya:** Loads project `GLOSSARY.md` / `CHARACTERS.md` / `STYLE.md`, activates translator → deterministic audit → reviewer pipeline and opens the Honya Bible drawer.
   - **Swarm:** Enables multi-worker orchestration with Goal/Work-Group Overview and Shared Board.
2. **Permission Policy (`Manual` | `Auto` | `Full access`):**
   - Kept intact from ADR 0024 (`Manual` < `Auto` < `Full access`, always-prompt list enforced in Rust in all modes).

### 5.4 Multimodal Model + Reasoning-Effort Picker

Upgrade `Model` (`src/ai/src/providers.rs:95-119`), `ModelPickerItem` (`src/ai/src/model_picker.rs:58-70`), and `ModelPickerView` (`src/ai-ui/src/model_picker.rs`):
- Extend `Capabilities` (`providers.rs:95-100`, `types.ts:192-196`) with `audio: bool`, `reasoning: bool`, `fast: bool`, and `effort_levels: Vec<ReasoningEffort>` (`Low | Medium | High | Max`).
- Render crisp monochrome/tinted micro-badges on each model row in `ModelPickerView`:
  - `👁` Vision | `🎬` Raw Video+Audio | `⚡` Fast | `🧠` Reasoning | context size (`200k` / `1M`).
  - Filterable by typing `vision`, `video`, or `reasoning` in the picker search box!
- Add a compact **Effort segmented pill** (`Low | Med | High | Max`) at the bottom of `ModelPickerView` (and inline on the model button label, e.g. `Sonnet 4.6 · High`) whenever the chosen model supports configurable reasoning effort.

---

## 6. Domain-Native Rich Artifacts, Interactive Review & Pinned Approvals

### 6.1 Rich Markdown, Thinking Disclosures & Clickable Subtitle Pills

1. **Structured Block Renderer (replacing flat `StyledText` in `answer.rs`):**
   - Parse streaming assistant text incrementally into blocks (paragraph, heading, bullet/ordered list, table, blockquote, fenced code block with language badge + `Copy` button + `Apply to Line`/`Run Macro` for `ass`/`hss`/`lua` blocks).
   - Keep `StyledText` selection & right-click Copy/Select-All (`answer.rs:145-210`) plus citation hover popovers (`answer.rs:413-511`).
2. **Collapsible Thinking / Reasoning Block:**
   - Add `{ sessionUpdate: "thinking_chunk", text: string }` and `{ sessionUpdate: "thinking_done", durationMs: number }` to `SessionUpdate` (`protocol.ts:238-252`).
   - While streaming, display a single compact pulsing row (`▸ Thinking… 2.4s` with latest 1-line preview); once complete, collapse to `▸ Thought for 3.2s` (expandable on click, never cluttering the scrollback).
3. **Clickable Timestamp & Line Pills (Subtitle-First Deep Links):**
   - Automatically detect and linkify domain references in assistant text, tool summaries, and Swarm board posts:
     - **Timestamp pills** (`[▶ 04:12.40]` or `0:04:12.40`): clicking calls HA1 `video.seek` (seeks video frame + centers audio waveform) and flashes the playhead!
     - **Line pills** (`[L142]` or `[L120–L148]`): clicking calls `controller.select_line(document, line)` (`agent_controller.rs:1340-1352`), scrolling the Grid and focusing the Line Editor!
     - **Style / HSS pills** (`[Style: Sign-Neon]`, `[HSS: op-glow]`): clicking opens Style Editor or Node Effect Editor focused on that asset.

### 6.2 Before/After Subtitle Diff & Visual Frame/Clip Comparison Cards

Upgrade `render_proposal_item` (`items.rs:623-900`) and `render_change_item` (`timeline.rs:509-555`) into rich, domain-native verification cards:

- **Word-Level Subtitle Diff:** Reuse `word_diff_runs` from `src/ai-ui/src/review_strip.rs:28-50` inside `diff_rows` (`items.rs:288-388`) so tag edits (`\pos`, `\fax`, `\blur`) and dialogue tweaks highlight exact changed words/tags rather than repeating whole lines.
- **Inline Rendered Frame Comparison (for Typesetting / Visual Tools / `.hss`):**
  - When a turn edits styled/positioned/drawn lines or invokes `get_frame` / `typeset.*`, attach a compact **Visual Verification Card** holding `{ before_frame_path, after_frame_path, time_ms, line_id, crop_rect }`.
  - Provide a 3-mode toggle (`[Before | After | Split]` or click-hold-to-compare) rendered via GPUI `img(...)` with a `Jump to 04:12.40` button and one-click **`Keep`** / **`Undo`** / **`Edit`** controls.
- **Burned Preview Clip Player:**
  - For motion-tracked signs, karaoke `\k` effects, or `.hss` animations, allow the backend/tool to attach a short rendered preview clip (`clip_path`, `start_ms`, `end_ms`, `fps`, `poster_path`).
  - Render an inline poster thumbnail with `[▶ 2.4s Preview]` play/pause loop right inside the thread (decoded via HikariSub's existing media decoder into a tiny bounded preview surface, or one-click **"Play Range in Video Panel"**).

### 6.3 Collapsible Tool-Run Groups & Batch Code-Edit Summaries

Eliminate the wall of 20+ raw tool rows (`items.rs:463-563`):
- **Consecutive Read/Inspect Grouping:** Collapse adjacent read-only tool calls (`read_lines`, `find_lines`, `get_state`, `get_frame`, `web_search`, `read_skill`) within a single turn into one compact expandable row:
  - Running: `⟳ Reading lines 120–268 & inspecting frame 04:12.40 (4 steps)…`
  - Done: `▸ Inspected 148 lines, 2 frames, 1 style · 1.4s` (clicking expands individual calls with formatted key/value params instead of raw 1-line JSON).
- **Batch Code-Edit / Script Summary Card:**
  - When the agent executes a batch code-edit script, Lua automation macro, or large `document.apply` (> 10 lines), render a single crisp summary card:
    - Header: `Edited 148 lines via script (+2 / -0 styles) · ep04.ass`
    - Expandable tabs: `[Diff (148)]` (virtualized preview with jump-to-line) | `[Script]` (syntax-highlighted code) | `[Log]`
    - Actions: **`Keep All`** | **`↩ Atomic Undo`** (single HA1 macro transaction undo step) | **`Open in Review`**.

### 6.4 Pinned Action Dock (Above Composer)

Move all *open* user-blocking cards (`proposal`, `ask`, `script`, `install`, `estimate`, and interactive `ask_user` multiple-choice/form questions) out of the scrolling timeline body into a **Pinned Action Dock** fixed directly between the timeline and the composer:
- **Zero scrollback loss:** Even if the user scrolls up 100 messages to inspect prior context or switches to the Swarm Overview, pending approvals remain visible and keyboard-reachable (`Alt+A` Allow / `Alt+D` Decline when dock is focused).
- **Queue pagination when multiple items await:** Shows `⚠ 1 of 3 pending · [‹ Prev] [Next ›]` (critical when Swarm workers raise parallel permission prompts—every prompt clearly displays the worker badge, e.g., `ts-signs asks to…`, preserving ADR 0024 / `multi-agent-orchestration.md` §4.4 human-only approval attribution).
- **Audit trail preserved:** Once answered, the card moves cleanly into its chronological slot in the timeline in its compact 1-line resolved state (`✓ Applied "Match neon sign" · 1 line`).

---

## 7. Integrated Custom Swarm UI (Unified with the AI Panel)

Rather than hiding multi-agent work inside a separate detached window or cramming 6 workers into depth-1 read-only cards (`items.rs:2009-2189`), integrate a first-class **Swarm UI** directly into `AgentPanelView`, following Antigravity's `swarm_pane/SKILL.md` model adapted to subtitle production.

### 7.1 Unified Navigation: `[Thread | Overview | Board]`

- Every normal thread starts in single-agent **Thread** view (zero extra chrome for simple chats).
- When a thread launches a Swarm (via `Swarm` mode, `/swarm`, a Honya Episode preset, or `>= 2` delegated workers), a compact 24 px segmented switch appears in the panel header:
  - **`Thread`**: The coordinator conversation with the user (unchanged ergonomics).
  - **`Overview`**: Live mission control (Goal Banner + Outcome Work Groups + Honya Bible + Visual QA Timeline).
  - **`Board`**: Live `@mention` feed between coordinator and workers with unread count badge (`Board (4)`) and direct user steering input.

### 7.2 Swarm Overview Sub-View

1. **Goal Banner (from `swarm_pane` `plan.json`):**
   - `goal.title` (4–8 words, bold) + `goal.line` (≤ 12 words, muted) + overall progress bar, active/total worker count, aggregated cost (`$1.42 / $5.00`), elapsed time, and global **`Pause All`** / **`Stop Swarm`** buttons.
2. **Outcome-Grouped Work Matrix (Never Raw Flat Agent Lists):**
   - Groups map to subtitle production deliverables (e.g., *Dialogue Translation & TLC*, *Typesetting & Signs*, *OP/ED Karaoke*, *Timing & Snapping*, *QC & Mux*), or per-scene groups for heavy typesetting episodes.
   - Each worker row shows:
     - **State dot & label:** `working` (accent pulse), `waiting` (muted idle), `needs_you` (warning highlight + direct `Review` jump to Pinned Action Dock), `done` (success), `stopped` / `failed` (danger).
     - **Identity & Model badge:** e.g. `ts-signs · Gemini 2.5 Pro 🎬`, plus enforced write-scope badge (`ep04.ass · L140–165` or `14 signs`).
     - **Live per-worker controls:**
       - **`Pause` / `Resume`** (`_hikari/swarm.worker.pause` / `resume`)
       - **`Steer`** (focuses quick inline `@ts-signs …` prompt box)
       - **`Model ▾`** (opens `ModelPickerView` scoped to that waiting/stopped worker to switch models in-place while preserving its conversation—matching `$swarm` `model` action!)
       - **`Inspect`** (opens worker's thread in split drawer or read-only/steerable drill-down)
       - **`Kill`** (terminates worker after confirming/landing staged edits into `AiReviewHub`).
3. **Honya Glossary / Character Bible Drawer:**
   - Docked side-by-side in Studio mode (`>= 840 px`) or toggled via `[Bible]` drawer button in Narrow/Split modes.
   - Displays live project `GLOSSARY.md` (with `🔒 hard_locked`, `preferred`, `forbidden` badges and one-click conflict resolution when a worker proposes a conflicting term), `CHARACTERS.md` (pronouns, honorifics, speech register, Actor mapping), and `STYLE.md` notes.
   - Edits write back via HA1 `translation.project_write` and immediately notify active translator/TLC workers.
4. **Visual QA Timeline (Subtitle Adaptation of `swarm_pane` Screenshot Timeline):**
   - Workers flag rendered frames or burned preview clips during typesetting/QC (`Artifact: frame|clip | <path> | <time_ms> | <line_id> | <caption <= 10 words>`).
   - Displays a horizontal scrollable strip (or grid in Studio drawer) of thumbnails with timestamp, line pill, worker name, and QA status (`Pending`, `Approved`, `Fix Requested`).
   - Three one-click actions per card:
     - **`Jump`**: seeks Video/Audio to `time_ms` and selects `line_id` in the Grid.
     - **`Approve`**: marks artifact approved and keeps its staged edits in `AiReviewHub`.
     - **`Request Fix`**: opens a 1-line inline note pre-addressed to `@<worker> Fix [L<id>] at [▶ <time>]: ...` and posts it to the Shared Board, waking the worker immediately!

### 7.3 Shared Board Sub-View

- Chronological, virtualized feed of inter-agent and user messages with `@mention` highlighting (`@coordinator`, `@tl-act1`, `@ts-signs`), clickable timestamp/line pills, and inline artifact thumbnails.
- Filter bar: `All` | `Mentions of me / Needs attention` | per-worker chip filter.
- Dedicated Board Composer at the bottom with a target recipient pill (`@all`, `@coordinator`, `@ts-signs`, …) so the user can steer any specialist directly without breaking coordinator context.

### 7.4 Protocol Seam (Composing with Companion Backend Research)

To keep UI work decoupled from backend implementation, define clean additive JSON-RPC notifications/requests over `src/ai-sidecar/src/protocol.ts` (protocol v1 backward-compatible optional extensions):

```ts
// Sidecar -> Host notifications (SessionUpdate union extensions)
| { sessionUpdate: "thinking_chunk"; text: string }
| { sessionUpdate: "thinking_done"; durationMs: number }
| { sessionUpdate: "artifact"; artifact: DomainArtifact } // frame pair, clip, batch edit summary
| { sessionUpdate: "swarm_plan"; plan: SwarmPlan }        // goal + outcome groups + tasks
| { sessionUpdate: "swarm_roster"; workers: SwarmWorkerState[] }
| { sessionUpdate: "swarm_board_post"; post: SwarmBoardPost }
| { sessionUpdate: "swarm_qa_item"; item: VisualQaItem }
| { sessionUpdate: "honya_bible_updated"; revision: number; conflicts: number }

// Host -> Sidecar requests
// _hikari/swarm.post      { sessionId, to: string[], text, attachments? }
// _hikari/swarm.worker    { sessionId, workerId, action: "pause"|"resume"|"kill"|"model", model? }
// _hikari/swarm.qa_decide { sessionId, itemId, verdict: "approve"|"request_fix", note? }
```

---

## 8. GPUI Component, Retained Caching (`#2690`), Accessibility & i18n Architecture

### 8.1 Sub-Entity Caching Topology (`#2690` Compatible)

Commit `88f130135d` (`#2690 PR 2`) wraps every docked, sidebar, and floating panel in `cached_panel_view(panel)` (`src/dock/src/chrome.rs:342-383`, `src/dock/src/sidebars.rs`, `src/dock/src/floating.rs`), backed by `altqx/gpui` `v0.3.0-hikari.27` with sound `dirty_entities` invalidation.

To ensure AI streaming, video playback, and Grid scrolling stay silky smooth and never blow CPU budgets:

```text
AgentPanelView (cached by Dock; only invalidates on layout tier / view-tab / open-thread-id change)
 ├── PanelHeaderView (.cached)         — invalidates on title, mode, tab, or running/needs-you count
 ├── ThreadRailView (.cached)          — virtualized gpui::list; invalidates ONLY on index/filter/selection
 ├── MainStageContainer
 │    ├── TimelineView                 — virtualized gpui::list (ListState) for settled turns/cards
 │    │    └── StreamingTailView       — ISOLATED live leaf for active streaming text/thinking/tool!
 │    ├── SwarmOverviewView (.cached)  — invalidates on swarm_roster / swarm_plan / swarm_qa_item
 │    └── SwarmBoardView (.cached)     — virtualized gpui::list for board posts
 ├── PinnedActionDockView (.cached)    — invalidates ONLY when open asks/proposals change
 ├── QueueStripView (.cached)          — invalidates ONLY when Vec<QueuedMessage> changes
 └── ComposerView (.cached)            — invalidates ONLY on text input / chips / meter / model change
```

**Concrete GPUI Performance Rules:**
1. **Isolate the 60 Hz streaming leaf:** Streaming deltas (`agent_message_chunk`, `thinking_chunk`) update ONLY `StreamingTailView`'s entity via `cx.notify()`. Because `ThreadRailView`, `ComposerView`, `PinnedActionDockView`, and settled items in `TimelineView` are separate entities or virtualized list rows, GPUI replays their cached `Scene` ranges instead of re-laying out the whole panel!
2. **Coalesce controller notifications by topic (`src/ai-ui/src/agent_panel/controller_events.rs`):** Split the monolithic `ControllerEvent::Changed` into typed dirty bits (`ThreadsIndex`, `TimelineTail`, `TimelineFull`, `PendingActions`, `SwarmRoster`, `SwarmBoard`, `Models`, `Meter`) so a token chunk never calls `refresh_model_picker(cx)` (which it currently does at `controller_events.rs:71`!) or re-queries `controller.threads()`.
3. **Virtualize every unbounded list:** Use `gpui::list(ListState)` (matching `ReviewPanelView` at `review_panel.rs:148`) for `TimelineView`, `ThreadRailView`, `SwarmBoardView`, and expanded batch-diff previews—never a raw `div().overflow_y_scroll()` iterating 500+ items.
4. **Zero `window.refresh()` calls:** All updates target specific sub-entities (`cx.notify()`). Verify via a GPUI integration test that streaming 50 chunks into `StreamingTailView` causes **0** re-renders of `ThreadRailView`, `ComposerView`, and sibling docked panels (Grid/Video/Audio).
5. **Bounded GPU image cache for Visual QA thumbnails:** Decode frame crops / QA thumbnails on a background task into downscaled `Arc<RenderImage>` (`<= 320x180` for strip cards, `<= 960x540` for expanded comparison), evicted via a fixed-capacity LRU (e.g. 32 frames) so long Swarm sessions cannot leak GPU texture memory.

### 8.2 Accessibility, Keyboard Ergonomics & i18n

- **AccessKit Roles & Live Regions:**
  - `ThreadRailView`: `Role::Navigation` + `Role::List` with `aria_selected`, `aria_label` including status (`"Ep 04 Swarm, 3 running, 1 needs approval"`).
  - `TimelineView`: `Role::List` / log semantics; each turn is a focusable `Role::Group` with arrow-key navigation.
  - `PinnedActionDockView`: `Role::Region` labeled `"Pending approvals"`; arriving approvals trigger a polite announcement via `AnnouncementHostHandle` (`hikari_a11y`, already used in `model_picker.rs:514-521`).
  - `VisualQaTimeline`: every frame/clip card exposes `aria_label` with timestamp, line number, worker name, caption, and status; keyboard-operable `Jump`, `Approve`, `Request Fix`.
- **Keyboard Shortcuts (Zero Conflicts with Grid/Video/Audio):**
  - `Ctrl+Shift+H` (inside Agent panel): toggle Thread Rail / Drawer.
  - `Ctrl+K` (inside Agent panel): quick-jump / search threads.
  - `Shift+Tab` (inside Composer): cycle Workflow Mode (`Ask` → `Edit` → `Plan` → `Honya` → `Swarm`).
  - `Enter` / `Ctrl+Enter` while running: Queue vs Steer now.
  - Double-`Esc` on empty composer: open Turn Rewind menu.
  - `Ctrl+1` / `Ctrl+2` / `Ctrl+3` (inside Swarm thread): switch `Thread` / `Overview` / `Board`.
- **Four-Theme & High-Contrast Parity (`src/theme/src/tokens.rs`):**
  - Every tinted surface (selected row, diff added/removed background, status badge, warning banner) uses `ResolvedTheme::tint_fill` (`tokens.rs:424-437`), which automatically converts alpha fills into 1 px high-contrast rings on `HighContrastLight` and `HighContrastDark`.
  - No hardcoded hex colors anywhere (clean up the lone exception pattern where Google search suggestions used raw hex in `answer.rs:527-576`—keep brand-required widgets isolated).
- **RTL & Fluent i18n (`i18n/`):**
  - All horizontal rows use `flow_row(cx)` and `padded(...)` (`src/ai-ui/src/direction.rs`) so Arabic/Hebrew locales mirror layout, chevrons, and rail edges automatically.
  - All new UI copy lives in Fluent `.ftl` files under `i18n/` with plural rules (`count`) and zero English prose in `src/ai` or `src/thread-store`.

---

## 9. Proposed `v0.1.0-beta.9` Issue Cards

Each card below is sized for an independent, reviewable PR with explicit crate ownership, clear dependency edges, and high-signal test requirements (per `AGENTS.md`). They compose cleanly with the companion backend work (AI Harness, MCP Skills, Video/Audio Clips, Batch Code-Edit, and Honya Swarm Orchestrator).

### Dependency Graph

```text
Card 1 (Thread Store v2 + FTS + Fork)
  ├──► Card 2 (Adaptive Panel Layout + Thread Rail + Quiet Cleanup + #2690 Sub-Entity Caching)
  │      ├──► Card 3 (Rich Timeline: Markdown, Thinking, Tool Groups, Pills & Pinned Action Dock)
  │      ├──► Card 4 (Rich Composer: @ Mentions, Token Budget, Multi-Queue, Modes & Multimodal Picker)
  │      ├──► Card 5 (Checkpoint Rewind + Domain Artifacts: Word Diff, Frame/Clip QA & Batch Code-Edit Cards)
  │      └──► Card 6 (Unified Swarm UI: Overview Matrix, Honya Bible Drawer, Visual QA Timeline & Shared Board)
```

---

### Card 1 — `hikari-thread-store` v2: Metadata, Episode Groups, Full-Text Search Index & Thread Forking
- **Crate Scope:** `src/thread-store/`, `src/ai/src/thread.rs`, `src/ai/src/agent_threads.rs`, `src/ai/src/agent_controller.rs`
- **Dependencies:** None (foundation PR).
- **Deliverables:**
  - Upgrade `ThreadIndexRow` to v2 (`kind`, `workflow_mode`, `pinned`, `archived`, `unread`, `group_id`, `parent_id`, `forked_from_turn`, `turn_count`, `preview`, `swarm_workers`) with seamless v1 snapshot/journal read compatibility.
  - Add `groups.json` persistence (`ThreadGroup`) with auto-episode grouping and auto-tuck-when-settled helpers.
  - Add background-worker inverted-token full-text search index (`fts.idx` / CJK+Unicode tokenizer) with ranked `ThreadStore::search(query, filter) -> Vec<ThreadSearchHit>` including matched snippet and turn index.
  - Implement `AgentThreads::fork_from_turn(id, turn)` (cloning history + items up to turn `N` with fresh `cacheKey` and lineage) and multi-item `Vec<QueuedMessage>` queue replacing single-string `queued`.
- **Acceptance Criteria:**
  - Existing v1 thread files and truncated `.journal.jsonl` files recover identically without migration loss.
  - Full-text search matches body text, Japanese/CJK dialogue terms, file names, and titles in `< 10 ms` across 500 synthetic threads without blocking the caller thread.
  - Forking at turn `N` preserves original thread verbatim, creates a distinct `cacheKey`, and truncates history/items cleanly at turn `N`.
  - `cargo nextest run -p hikari-thread-store -p hikari-ai` green; `audit_low_value_tests.py --threshold 50` clean.

---

### Card 2 — Dock-Aware Adaptive AI Panel, Collapsible Thread Rail & `#2690` Sub-Entity Caching
- **Crate Scope:** `src/ai-ui/src/agent_panel.rs`, `src/ai-ui/src/agent_panel/threads.rs`, `src/ai-ui/src/agent_panel/controller_events.rs`, `src/dock/` (optional AI Studio `CenterOverlay` command hook), `i18n/`
- **Dependencies:** Card 1.
- **Deliverables:**
  - Fix Quiet baseline surface polarity (`roles.panel()` body, `roles.field()` inputs, 1 px `roles.line()` dividers, remove nested card-in-card borders).
  - Implement 3 responsive layout tiers (`Compact < 480 px`, `Split 480–839 px`, `Studio >= 840 px` + "Expand to AI Studio" button using `DockWorkspace::center_overlay` or floating window).
  - Build `ThreadRailView` (virtualized `gpui::list`) with Project/Global toggle, instant FTS search bar, status/kind filter pills (`Running`, `Needs Approval`, `Pinned`, `Archived`, `Honya`, `Swarm`), Pinned section, collapsible Episode Groups, and unread/needs-approval count mirroring to the dock sidebar badge.
  - Decompose `AgentPanelView` into `.cached(...)` sub-entities (`PanelHeaderView`, `ThreadRailView`, `TimelineView`, `StreamingTailView`, `PinnedActionDockView`, `ComposerView`) with topic-filtered `ControllerEvent` invalidation.
- **Acceptance Criteria:**
  - Switching between 340 px sidebar, 680 px docked pane, and 1000 px Studio/floating mode adapts cleanly with zero horizontal overflow in all 4 themes (Light, Dark, HC White, HC Black) and RTL.
  - GPUI integration test proves streaming updates into `StreamingTailView` do **not** trigger re-render of `ThreadRailView` or `ComposerView`.
  - No `window.refresh()` calls introduced; keyboard `Ctrl+Shift+H` and `Ctrl+K` navigate threads cleanly.

---

### Card 3 — Rich Timeline: Markdown Rendering, Thinking Disclosures, Grouped Tool Runs, Clickable Pills & Pinned Action Dock
- **Crate Scope:** `src/ai-ui/src/agent_panel/timeline.rs`, `src/ai-ui/src/agent_panel/answer.rs`, `src/ai-ui/src/agent_panel/items.rs`, `src/ai-sidecar/src/protocol.ts`, `src/ai/src/agent_threads.rs`, `src/ai/src/agent_controller.rs`, `i18n/`
- **Dependencies:** Card 2 (additive `thinking_chunk` / `thinking_done` events compose with companion Harness PR).
- **Deliverables:**
  - Replace linear `div()` timeline with virtualized `gpui::list` (`ListState`) + isolated `StreamingTailView`.
  - Implement incremental Markdown block rendering (headings, lists, tables, fenced code blocks with copy button, selection & citation hovers preserved).
  - Add collapsible `Thinking` disclosure block driven by `thinking_chunk`/`thinking_done`.
  - Parse and render clickable **Timestamp pills** (`04:12.40` → `video.seek`) and **Line pills** (`L142` → `select_line`) inside assistant text and summaries.
  - Group consecutive read/inspect tool calls into compact expandable timeline summaries with structured param/result views.
  - Extract all open `proposal`, `ask`, `script`, `install`, `estimate`, and `ask_user` cards into a **Pinned Action Dock** above the composer with pagination (`1 of N`) and AccessKit live announcements, leaving compact resolved rows in scrollback.
- **Acceptance Criteria:**
  - Scrolling a 300-item thread maintains smooth virtualized layout; pending approvals stay visible regardless of timeline scroll position.
  - Clicking a timestamp pill seeks the video/audio session; clicking a line pill selects the row in the Grid.
  - Markdown parser + pill detector unit tests cover nested ASS tags, escaped brackets, timestamps, and streaming partial chunks without panicking or losing selection ranges.

---

### Card 4 — Rich Composer: Domain `@` Mentions, Context Budget Bar, Multi-Queue Steering, Workflow Modes & Multimodal Model Picker
- **Crate Scope:** `src/ai-ui/src/agent_panel.rs`, `src/ai-ui/src/agent_panel/menus.rs`, `src/ai-ui/src/agent_panel/popups.rs`, `src/ai-ui/src/model_picker.rs`, `src/ai/src/model_picker.rs`, `src/ai/src/providers.rs`, `src/ai-sidecar/src/providers/types.ts`, `i18n/`
- **Dependencies:** Card 1, Card 2 (raw video/audio clip resolution hooks into companion Video/Audio & MCP Skills backend PRs, degrading cleanly when unavailable).
- **Deliverables:**
  - Upgrade `@` mention popover to resolve `@lines`, `@selection`, `@style`, `@hss`, `@frame`, `@video`, `@audio`, `@glossary`, `@skill`, `@thread`, and `@tab`, plus drag-drop and clipboard image paste.
  - Expand `/` slash menu (`/compact`, `/new`, `/fork`, `/rewind`, `/mode`, `/honya`, `/swarm`, `/skill`, `/clear-queue`).
  - Add active Context Chips + segmented **Token Budget Bar** with breakdown tooltip and one-click `/compact` (highlighting at `>= 80%`).
  - Build **Multi-Item Queue Strip** (`Enter` = Queue, `Ctrl+Enter` = Steer now, edit/reorder/remove).
  - Separate **Workflow Mode** (`Ask` / `Edit` / `Plan` / `Honya` / `Swarm`, `Shift+Tab` cycle) from **Permission Policy** (`Manual` / `Auto` / `Full access`).
  - Extend `ModelPickerView` with capability badges (`Vision`, `Video+Audio`, `Fast`, `Reasoning`, context window) and an inline **Reasoning Effort** selector (`Low` / `Med` / `High` / `Max`).
- **Acceptance Criteria:**
  - `@` mentions serialize exact typed context payloads and display accurate token estimates; selecting `@video` on a vision-only model shows a clear warning and keyframe fallback.
  - Model picker filters by capability keywords and persists effort selection per thread.
  - Multi-item queue preserves ordering across turns and delivers `Steer now` via `_hikari/session.steer`.

---

### Card 5 — Checkpoint Rewind Wiring & Domain-Native Visual Review / Batch Code-Edit Cards
- **Crate Scope:** `src/ai-ui/src/agent_panel.rs`, `src/ai-ui/src/agent_panel/items.rs`, `src/ai-ui/src/restore_dialog.rs`, `src/app/src/main.rs`, `src/ai-ui/src/review_strip.rs` (share `word_diff_runs`), `i18n/`
- **Dependencies:** Card 1, Card 3 (visual frame/clip artifacts & batch code-edit payloads compose with companion Video/Frame & Code-Edit backend PRs).
- **Deliverables:**
  - Wire `AgentPanelView::set_restore_checkpoint` in `AgentPanelRegistration` / `src/app/` so every turn's `Restore checkpoint` action works end-to-end; bind double-`Esc` on empty composer to open Rewind.
  - Upgrade `RestoreCheckpointView` to Claude Code's 3-scope rewind (*Restore subtitles + conversation*, *Restore subtitles only*, *Fork conversation from here*).
  - Upgrade `diff_rows` in proposal/change cards to use word-level diffs (`word_diff_runs`).
  - Add **Visual Frame Comparison Card** (`Before | After | Split` toggle + bounded LRU `RenderImage` cache + `Jump`/`Keep`/`Undo`) and **Burned Preview Clip Card** (`Play/Pause` loop or play range in Video panel).
  - Add **Batch Code-Edit Summary Card** ("Edited N lines via script (+X/-Y styles)" with expandable diff/script tabs and one-click **Atomic Undo**).
- **Acceptance Criteria:**
  - Rewinding a turn restores exact `AiReviewHub` subtitle state while respecting `also_my_edits` and updates thread history atomically.
  - Frame/clip LRU cache enforces bounded memory cap (tested via unit test inserting > capacity frames).
  - Word-level diff highlights exact ASS tag mutations cleanly in all 4 themes including High Contrast.

---

### Card 6 — Integrated Custom Swarm UI: Overview Matrix, Honya Bible Drawer, Visual QA Timeline & Shared Board
- **Crate Scope:** `src/ai-ui/src/agent_panel/swarm/` (new module: `mod.rs`, `overview.rs`, `board.rs`, `qa_timeline.rs`, `bible_drawer.rs`), `src/ai-ui/src/agent_panel.rs`, `src/ai-ui/src/agent_panel/sub_agent.rs`, `src/ai/src/agent_controller.rs`, `src/ai/src/tasks.rs`, `src/ai-sidecar/src/protocol.ts`, `i18n/`
- **Dependencies:** Card 2, Card 3, Card 5 + companion Honya Swarm Orchestrator backend PR (can land UI behind typed protocol DTOs + scripted fake-sidecar tests in parallel).
- **Deliverables:**
  - Add `[Thread | Overview | Board]` segmented switcher in `AgentPanelView` header for Swarm threads (and `Ctrl+1/2/3` shortcuts).
  - Build **Swarm Overview (`overview.rs`)**: Goal Banner (`goal.title` + `goal.line` + aggregate progress/cost), Outcome-Grouped Work Matrix (Translation, TLC, Typesetting, Timing, QC, Mux) with live worker states, write-scope badges, and per-worker `Pause`/`Resume`/`Steer`/`Model ▾`/`Inspect`/`Kill` actions.
  - Build **Honya Glossary / Character Bible Drawer (`bible_drawer.rs`)**: live locked/preferred/conflict glossary table, character speech/pronoun sheet, and one-click conflict locking synced with `translation.project_write`.
  - Build **Visual QA Timeline (`qa_timeline.rs`)**: scrollable strip of worker-flagged rendered frames and burned clips with `Jump` (seeks video & grid), `Approve` (keeps edits), and `Request Fix` (posts targeted `@<worker>` steer to Board).
  - Build **Shared Board (`board.rs`)**: virtualized `@mention` feed between coordinator, specialists, and user, with worker filters and direct `@worker` steering composer.
- **Acceptance Criteria:**
  - Scripted sidecar integration test drives a 4-worker Swarm (2 translators, 1 typesetter, 1 QC) emitting `swarm_plan`, `swarm_roster`, `swarm_board_post`, `swarm_qa_item`, and a child permission ask: verifies Overview grouping, Pinned Action Dock attribution, `Approve`/`Request Fix` roundtrip, and per-worker `Model` switch + `Stop`.
  - Adapts cleanly across Compact (`340 px`), Split (`680 px`), and Studio (`>= 840 px`) layouts in all 4 themes and RTL.
  - Zero English prose in Rust logic; all strings localized in `i18n/`; `cargo clippy --workspace --all-targets -- -D warnings` and `check-unsafe.py` clean.

---

## 10. Primary Sources

### Local Codebase (`altqx/hikari` at `195753e475`)
- `src/ai-ui/src/agent_panel.rs` (L56-195, L351, L371-415, L801-1195)
- `src/ai-ui/src/agent_panel/threads.rs` (L1-242), `timeline.rs` (L1-805), `items.rs` (L1-2293), `menus.rs` (L1-323), `popups.rs` (L1-363), `answer.rs` (L1-685), `sub_agent.rs` (L1-101), `controller_events.rs` (L1-150), `component.rs` (L1-134)
- `src/ai-ui/src/model_picker.rs` (L1-713), `review_panel.rs` (L1-680), `review_strip.rs` (L1-326), `restore_dialog.rs` (L1-173), `translation_run.rs` (L1-204)
- `src/thread-store/src/lib.rs` (L1-957)
- `src/ai/src/agent_controller.rs` (L1-350, L900-1370), `agent_threads.rs` (L1-250), `thread.rs` (L1-382), `tasks.rs` (L1-300), `providers.rs` (L1-160), `model_picker.rs` (L1-450)
- `src/ai-sidecar/src/protocol.ts` (L1-489), `src/ai-sidecar/src/agent/session.ts` (L1-300), `src/ai-sidecar/src/providers/types.ts` (L1-216)
- `src/dock/src/chrome.rs` (L342-383), `src/dock/src/sidebars.rs` (L1-120), `src/dock/src/workspace.rs` (L1-180)
- `src/theme/src/tokens.rs` (L1-489), `src/app/src/main.rs` (L575-620)
- `docs/ux/visual-language.md` (Quiet visual language, ADR 0033)
- `docs/research/hikari-ai-integration.md`, `docs/research/multi-agent-orchestration.md`, `docs/research/partial-redraw-and-playback-perf.md`, `docs/research/musescore-appearance.md`, `docs/research/musescore-shell.md`
- Local Swarm UI specification: `antigravity-acp/builtin/skills/swarm_pane/SKILL.md`

### External Primary Documentation (Verified 2026-12-25)
- **Zed:** Agent Panel (`https://zed.dev/docs/ai/agent-panel`), Agent Profiles (`https://zed.dev/docs/ai/agent-profiles`), Tools (`https://zed.dev/docs/ai/tools`), Skills (`https://zed.dev/docs/ai/skills`)
- **Cursor:** Agent Overview (`https://cursor.com/docs/agent/overview`), Agent Modes / Plan Mode (`https://cursor.com/docs/agent/modes`), Changelog (`https://cursor.com/changelog`)
- **VS Code / GitHub Copilot:** Chat Sessions (`https://code.visualstudio.com/docs/copilot/chat/chat-sessions`), Review AI Edits & Checkpoints (`https://code.visualstudio.com/docs/copilot/chat/review-code-edits`), Custom Agents (`https://code.visualstudio.com/docs/copilot/customization/custom-agents`)
- **Claude Code:** Checkpointing & Rewind (`https://code.claude.com/docs/en/checkpointing`), Subagents & Effort (`https://code.claude.com/docs/en/sub-agents`), IDE / VS Code Integration (`https://code.claude.com/docs/en/vs-code`)
- **T3 Code:** `pingdotgg/t3code` (`https://github.com/pingdotgg/t3code` — Sidebar V2 inbox/groups/pins, Orchestration V2 `delegate_task`, multi-scope diff review)
- **MuseScore Studio 4:** `musescore/MuseScore` v4.7.5 (`docs/research/musescore-appearance.md`, `docs/research/musescore-shell.md`)
