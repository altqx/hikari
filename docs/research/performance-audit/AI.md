# AI: performance and memory audit (beta.7, #1671)

Area: Hikari AI. That covers the C++ side (`src/backends/ai_*`, `src/app/ai_*`, `src/application/ai_*`), the controllers the AI QML reads (`agent_controller.cpp`, `inline_ai_controller.cpp`), the TypeScript sidecar (`src/ai-sidecar`) and the AI QML.
Source: `beta7-perf-src` at c0a3032e0, read-only.

Earlier findings this file extends and doesn't repeat:
- AUTO-11: the agent panel re-dumps the whole thread on every chunk.
- AUTO-12: JSON-lines peers rescan their buffer.
- AUTO-16: the sidecar host serializes each request twice.
- XCUT-14: the first sandboxed start rewrites ACLs.

Status: complete. 16 findings: 3 high, 8 medium, 5 low. The area map at the end lists what was only skimmed.

---

## AI-1: A translation or inline run rescans the whole Document for every Line, again for every finished Line

**Where**
- `src/app/inline_ai_controller.cpp:80-95` (`rowOf`, `lineOf`)
- `:690-705` (`dropEdited`), `:563-589` (`w.lineDone`), `:681-688` (`refreshed`)
- `:515-534` (`start`), `:436-455` (`plan`), `:884-906` (`results`), `:908-` (`notice`)
- `src/core/ass_load.cpp:19-27` (`Document::lines()`)
- `src/backends/ai_translation_run.cpp`, `answered`: one scan of the result lines for each job

**What happens**
- **Proves.** `Document::lines()` builds a new `std::vector<const LineRecord *>` over every section and record on each call. `lineOf` and `rowOf` call it and then scan it linearly. Neither keeps an index.
- **Proves.** `dropEdited()` calls `lineOf` once for every run Line still in the `Waiting` or `Changed` state. During a run, that is almost every Line.
- **Proves.** `w.lineDone` calls `dropEdited()` and then `emit runChanged()` for every finished Line.
- **Proves.** `TranslationRun::answered` delivers every Line's result in one loop, so the work above runs N times back to back. For each job it also walks the whole `lines` result array to find that job's key.
- **Proves.** `start()` and `plan()` call `lineOf`, `rowOf` and `neighboursOf` for every selected Line. Each of the three builds `lines()` again.
- **Proves.** `refreshed()` is part of the app's refresh fan-out (`application.cpp:2824`), which runs on every Document change. It calls `dropEdited()` as long as a run object exists.
- **Proves.** After the run, `results()` and `notice()` call `rowOf` for every run Line on each `runChanged`.
- How often:
  - About `2·N·L` per finished Line, where N is the number of run Lines and L the number of Lines in the Document.
  - About `2·N²·L` per run.
  - About `N·L` per edit while a run exists.
- What the user sees (infers): "Translate" or "Rewrite" on a whole episode freezes the window. A translation run freezes it in one burst when the pipeline answers. An inline run's cost grows with every Line that finishes.

**Evidence**
- **Proves:** the loops and the per-call vector build.
- **Infers:** wall time. For N = L = 2,000, a run does about 1.6·10¹⁰ pointer pushes and compares, plus 4·10⁶ vector allocations. That is seconds at the least.

**Impact:** high. One normal action, translating a whole file, stalls the GUI thread quadratically or worse.

**Measure**
- Open a 2,000-Line ASS file. Select all Lines and run Translate with the fake provider from `src/ai-sidecar/test/fixtures`.
- Measure GUI-thread time inside `TranslationRun::answered` and the summed time inside `w.lineDone`.
- Repeat with Rewrite, which goes through `InlineRun`, using 4 in flight.
- Not covered in `tests/perf`.

**Fix sketch**
- Local:
  1. Build `std::unordered_map<LineId, std::size_t>` from one `lines()` call per entry point (`start`, `plan`, `dropEdited`, `results`, `notice`) and pass the vector and the map down.
  2. In `dropEdited`, check only the Line that `lineDone` names. On `refreshed`, check only when the Document revision moved.
  3. In `answered`, index the result `lines` by key once.
- Deeper option: `core::Document` exposes a cached id-to-row index that is dropped on structural edits. Many areas would use it. See the Design section.

**Risk**
- The "stale" and "edited" marks must behave the same.
- No plugin or Lua API impact.
- Check for collision with the beta.8 and beta.9 cards (see the Cards section).

**Rust:** no for the controller fix. The id index itself comes from PERF-1's Rust Document (#1676).

---

## AI-2: Agent discovery runs inside QML property getters: PATH scans, canonical paths and, for mise or asdf shims, a blocking child process of up to 3 s

**Where**
- `src/app/ai_features.cpp:208` (`agentOnPath` → `findAgentCli`), `:214-218` (`acpCli` → `findAgentCli`)
- `:701-761` (`customAgents`, `acpAgents`), `:812-827` (`acpRefusal`)
- `src/backends/ai_agent_cli.cpp:240-302` (`resolveShim` with `waitForFinished(3000)`, `findAgentCli`)
- `src/app/agent_controller.cpp:421-427` (`ready`), `:429-437` (`foundAgent`), `:439-466` (`modelTextOf`), `:468-473` (`agentFound`), `:475`, `:597-615` (`defaultRef`, `defaultModelText`, `defaultModel`), `:749-772` (`models`), `:673-722` (`thread`)
- `src/app/agent_controller.cpp:243-251` (`w.agents`, used by `AgentThreads::targets()`)
- `src/ui/AgentPanel.qml`: `panel.agent.ready` is read by 15 bindings; `agent.thread`, `agent.defaultModel` and `agent.agents` are read too.

**What happens**
- **Proves.** `offersAgent` and `agentFound` call `findAgentCli(agent)`. That runs `QStandardPaths::findExecutable` once per PATH folder, which is a `stat` per folder, for "claude" and for "codex".
- **Proves.** `acpAgents()` calls `acpCli("opencode")`, `acpCli("agy")` and `customAgents()`.
  - `customAgents()` parses every custom-agent JSON row from settings and runs `findAgentCli` for each one.
  - `acpRefusal` then calls `canonicalFilePath()` on each program and on every project root.
- **Proves.** When the first match on PATH is a mise or asdf shim, `findAgentCli` runs `mise which <agent>` or `asdf which <agent>` with `QProcess::waitForFinished(3000)`, on the calling thread. Nothing caches the result.
- **Proves.** These run from Q_PROPERTY getters:
  - `ready`, `models`, `agents`, `defaultModel` and `defaultModelText`, on `modelsChanged`. That signal fires on every `ai.*` settings change and on `providersChanged`.
  - `thread`, on `threadChanged`. For an agent thread, `thread()` calls `modelTextOf`, which calls `acpAgents()` once, and twice when the model is an external agent.
- **Proves.** `threadChanged` fires on every streamed chunk (AUTO-11). For a Claude, Codex or ACP thread, each chunk therefore does at least `acpAgents()`: 2 PATH scans and the canonical-path calls.
- **Infers.** QML calls the getter once for each binding that reads it. So one `modelsChanged` does the discovery up to about 20 times in the panel alone.
- What the user sees (infers):
  - Every keystroke in an AI settings field that writes `ai.*` stutters.
  - Agent threads stream slower than provider threads.
  - On a machine where `claude`, `codex` or `opencode` is a mise shim, each of these events can block for up to 3 s per shim. That looks like a hang.

**Evidence**
- **Proves:** the call chains above.
- **Infers:** the getter call counts per notify, and the cost of a PATH scan, which grows with the number of PATH entries.

**Impact:** high on machines with version-manager shims, medium otherwise. It is per chunk and per settings change, on the GUI thread.

**Measure**
- Put a mise shim for `claude` first on PATH. Open the agent panel and stream an answer on a Claude thread.
- Count `findAgentCli` calls and time them with a `QElapsedTimer` or perf, per chunk and per toggle of an `ai.*` setting.
- Not covered in `tests/perf`.

**Fix sketch**
- Deeper module: an `AgentCatalog`.
  - Interface: `found(agent)`, `acp()` and `refresh()`.
  - It resolves PATH, shims and canonical paths on a worker thread once, at AI on.
  - It refreshes on `checkAgents()`, on a project change and on a custom-agents settings change.
  - It emits `changed` when the answers move.
- `AiFeatures` and `AgentController` read cached values. `resolveShim` moves to the worker.
- Smallest local step: memoize `findAgentCli` per name until `checkAgents()` or a PATH change. Also cache the `acpAgents()` result in `AiFeatures`.

**Risk**
- An agent installed while the app runs is noticed only on refresh. That matches Settings › AI's "Check" button.
- The sandbox refusal reasons must stay the same.

**Rust:** yes when it is reworked (#1311 Q1070). An `AgentCatalog` is Qt-free: PATH scan, canonical paths and `mise which` through `std::process`, run on PERF-14's TaskPool. The seam is a cxx bridge returning `struct AgentFound { name, path, real_path, shim }`. `AiFeatures` keeps a thin C++ adapter until the cxx-qt fork passes.

---

## AI-3: Every tool call, usage update and plan update rewrites the whole thread file on the GUI thread

**Where**
- `src/backends/ai_agent.cpp:2234-2240` (`touch` → `m_store->save`)
- `:642-653` (`ThreadStore::save`: `thread.toJson().dump()` into `QSaveFile`)
- `:533-563` (`toJson` copies `history` and `items` by value into a new `Json`)
- `:1320-1431` (`sessionUpdate`: every kind except `agent_message_chunk`, `history` and `compaction_failed` ends in `touch`)
- 29 `touch(` call sites in `ai_agent.cpp`

**What happens**
- **Proves.** `touch` saves synchronously. `save` deep-copies the thread's `history` and `items` into a new `Json` object, serializes it, and writes it through `QSaveFile`: a temp file, then a commit by rename.
- **Proves.** One model request with one tool call produces at least `tool_call`, `tool_call_update` and `usage`. Each one triggers `touch`, so the file is rewritten at least 3 times per request. A turn makes up to 64 requests (`kMaxTurnRequests`, `session.ts:37`).
- **Proves.** `history` holds every message, including full tool results such as `lines.list` pages of up to 5,000 Lines. Only images are stripped (`withoutImages`, `:161-172`). `items` also holds tool output, clipped to `kOutputChars`.
- How often: per tool call and per request, for every running thread. Sub-agents run up to 4 at once.
- What the user sees (infers): agent turns on long threads make the editor hitch at every tool call. The hitch grows with the thread. On slow disks or network home folders it is worse.

**Evidence**
- **Proves:** the synchronous write, the deep copy and the frequency.
- **Infers:** the write cost. Per save it is `O(size of history + items)`, so a turn costs `O(requests × thread size)`.
- **Infers:** whether `QSaveFile::commit` fsyncs depends on the platform and the Qt version.

**Impact:** high for long agent sessions. The cost is per tool call, on the GUI thread, and grows without bound.

**Measure**
- Replay a 200-request session through the fake sidecar, with `lines.list` results of 5,000 Lines.
- Time `ThreadStore::save` per call, sum it per turn, and take the heaptrack peak inside `toJson`.
- Not covered in `tests/perf`.

**Fix sketch**
- Local:
  1. `toJson` borrows, through a writer that takes `const Json&` members, instead of copying.
  2. `touch` marks the thread dirty and starts a 1 s single-shot timer. The timer saves dirty threads. Also save at turn end, on quit and on `remove`.
- Deeper option: `ThreadStore` gets `markDirty(id)` and `flush()`, and writes on a worker. History becomes append-only, for example a JSON-lines log per thread, so a save appends new messages instead of rewriting.

**Risk**
- A crash loses at most the last second, and the sidecar keeps its own history for the open session.
- Thread file format version 1. An append-only log needs a version bump and a reader for v1.

**Rust:** yes when `ThreadStore` is reworked (#1311 Q1070). The store is Qt-free apart from `QSaveFile` and `QDir`. It would write through PERF-14's Rust file writer (#1689), and the thread file is a byte oracle: v1 files written by C++ must read back the same. The seam is `save(id, json bytes)`, `load_index()` and `load(id)`, with `api::Json` staying C++ until the JSON parser moves.

---

## AI-4: All threads are parsed into memory at AI start and kept there, with no limit, and each live thread's history is held up to three times

**Where**
- `src/backends/ai_agent.cpp:625-640` (`ThreadStore::load`: every `*.json` file, `readAll` and `Json::parse`)
- `:684-692` (the `AgentThreads` constructor loads all of them)
- `src/app/agent_controller.cpp:212-232` (`apply` builds the store when AI turns on, including at startup)
- `:1099-1125` (`openSession` sends `{"history", thread.history}` in full)
- `src/ai-sidecar/src/agent/session.ts:136` (`this.history = [...params.history]`)

**What happens**
- **Proves.** With AI on, startup reads and parses every thread file ever saved, on the GUI thread. No retention, count limit or lazy load exists. The grep for prune, retention and limits found only the 31-day spend window.
- **Proves.** Each thread keeps `history`, the model's messages including tool results, and `items`, the timeline, which repeats answer text and clipped tool output. Both stay resident as `api::Json` trees for every thread, open or not.
- **Proves.** Opening a session copies the whole `history` into the `session/new` params. That is dumped once more by AUTO-16. The sidecar keeps its own copy for as long as the session is open.
- How often: once per start with AI on, plus resident memory. Once per session open per thread.
- What the user sees (infers): startup gets slower and RSS rises as AI threads pile up, even for users who never open the panel in that session.

**Evidence**
- **Proves:** the load-all, the resident trees and the copy into the sidecar.
- **Infers:** the size. RSS is about `k × Σ thread file bytes` for some constant `k > 1`, from the `Json` node overhead.

**Impact:** medium. It grows slowly but without a ceiling, and it adds to startup.

**Measure**
- Seed `ai/threads` with 100 threads of 1 MB each. Measure startup to first usable window and the heaptrack peak, with AI on and with AI off.
- Not covered.

**Fix sketch**
- Deeper module: `ThreadStore` keeps a small index file (id, title, updated, cost, project, files) for the thread list. It loads `history` and `items` only for the open thread and for running ones, and drops them after an idle time.
- Optional retention setting, for example archiving threads older than N days. That is a product call.

**Risk**
- `threads()`, `spentToday` and the child-task lookups read fields from every thread. Those fields must go into the index.
- The thread file format stays version 1 if the index is a separate cache.

**Rust:** no.

---

## AI-5: External agents' deltas skip the 16 ms coalescing, and the panel re-lays out the whole answer per chunk

**Where**
- `src/ai-sidecar/src/agent/session.ts:38-39`, `:102-117` (`kChunkMs`: the built-in agent coalesces text to one chunk per 16 ms)
- `src/ai-sidecar/src/agents/codex.ts:344-348` (`item/agentMessage/delta` → `agent_message_chunk` per delta)
- `src/ai-sidecar/src/agents/acp.ts:260-265` (per ACP chunk)
- `src/ui/AgentPanel.qml:1303-1323` (`textItem`: `text:` is the whole answer, as RichText through `citedText` when cited)
- `:562-565` (the thread list's `model:` is a JS `.filter` over `agent.threads`)

**What happens**
- **Proves.** Codex and ACP deltas are forwarded one by one, with no timer. So AUTO-11's per-chunk cost and AI-2's `thread()` cost run per delta, often a handful of characters.
- **Proves.** Each chunk resets the last answer's `TextEdit.text` to the full answer plus " ▍". When the item has citations, `citedText` builds HTML for the whole answer in C++ and the TextEdit parses it as rich text.
- **Proves.** `threadChanged` also emits `threadsChanged` (`agent_controller.cpp:298-303`). The `threads()` QVariantList is rebuilt, and the JS `.filter` makes a new array, which resets the thread ListView's model.
- How often: per delta for Codex and ACP agents. Per 16 ms for the built-in agent.
- What the user sees (infers): long answers from Codex or ACP agents stutter more than the built-in agent's. Typing in the composer lags while an answer streams.

**Evidence**
- **Proves:** that no throttle exists on the external-agent paths, and the full-text binding.
- **Infers:** the cost per delta. Text layout is `O(answer length)`, so an answer costs `O(deltas × length)`.

**Impact:** medium. It multiplies AUTO-11 for external agents.

**Measure**
- Use the fake Codex (`test/fixtures/fake-codex.ts`) with 5,000 one-word deltas. Count `sessionUpdate` per second on the Qt side and measure frame times in the panel with the QML profiler.
- Not covered.

**Fix sketch**
- Local, sidecar: move the 16 ms coalescer out of `AgentSession` into the `send` that `AgentSessions.open` builds, so every session kind gets it.
- Local, QML: append only the new text to the last answer. With AUTO-11's `updateLast`, the row's `text` role changes, but rich text is built once the answer ends (or throttled).
- Local: the thread list's filter becomes a C++ proxy model, or is computed only while `showingThreads` is true.

**Risk**
- Chunk order and the `answerStart` offsets (AUTO-11 risk) must be kept.
- The protocol is unchanged.

**Rust:** no.

---

## AI-6: Every model request sends the whole conversation through the GUI thread, encoded about six times

**Where**
- Sidecar:
  - `src/ai-sidecar/src/agent/session.ts:209-254` (`run`: one `complete` per request, with `messages: this.history`)
  - `src/ai-sidecar/src/providers/relay.ts:34-56` (`relayFetch`: `await request.arrayBuffer()`, then `new Uint8Array`)
  - `relay.ts:118-121` (`Buffer.from(body).toString("base64")`)
  - `src/ai-sidecar/src/rpc.ts:109-112` (`JSON.stringify` of the line, then `encoder.encode(line).length` only to measure it)
- Qt:
  - `src/backends/ai_http_relay.cpp:282-330` (`request`: parse the line, `fromStdString` the base64, `fromBase64Encoding`)
  - `:356-360` (`guardBody` scans the body)
  - `:430-450` (`send`: copies the header vector, `sendCustomRequest(..., exchange->body)`)
  - Responses: `:460-470` (each `readyRead` → `readAll` → `Redactor::push`, which copies `m_pending + chunk` and runs `replace`) → base64 → `Json` → `notify` (dumped twice, AUTO-16)

**What happens**
- **Proves.** The sidecar has no network (ADR 0029), so every provider request goes over stdio to Qt.
- **Proves.** The request body is the full prompt: system prompt, tool definitions, and every message of `history`. One request is serialized in this order:
  1. The SDK serializes the body.
  2. `arrayBuffer` copies it.
  3. `Uint8Array` copies it.
  4. Base64 encodes it, making it 4/3 the size.
  5. `JSON.stringify` builds the line.
  6. `TextEncoder` encodes the line, only to measure its size.
- **Proves.** Qt then, on the GUI thread:
  1. Parses the line into `Json`.
  2. Copies the string into a `QByteArray`.
  3. Decodes the base64.
  4. Copies the body into the request.
- **Proves.** The response comes back the same way. Each `readyRead` costs a redactor copy and scan, base64, and a `Json` dump. The sidecar decodes the base64 with `Buffer.from` (`relay.ts:84-87`).
- How often: per model request, up to 64 per turn. Each request carries the whole history, so a thread of n messages costs `O(n²)` bytes across its life.
- What the user sees (infers): on long threads, every agent step costs the GUI thread several passes over a body of several MB.

**Evidence**
- **Proves:** the copy chain.
- **Infers:** time and size. Per request it is about `10 × body bytes` of copying, about 4 passes of it on the GUI thread.

**Impact:** medium. It is per request and grows with thread length. Prompt caching cuts the provider's cost but not this one.

**Measure**
- Use a thread with 300 KB of history and a scripted 20-request turn (`test/agent/scripted.ts`). Time `HttpRelay::request` and the response `readyRead` handlers per request, and take heaptrack peaks.
- `tests/perf` has nothing for it.

**Fix sketch**
- Local, sidecar: drop the `encoder.encode(line).length` pass and use `Buffer.byteLength(line)`. Pass the `Request` body through once, without the `Uint8Array` copy.
- Local, Qt: take the base64 field without copying it (parse into a `string_view`), and decode straight into `exchange->body`.
- Deeper: a binary side channel for bodies. Length-prefixed frames on the same pipe, or a second pipe, would remove base64 and JSON escaping both ways. That is a protocol change (`kSidecarProtocolVersion`), so it belongs in a later wave.
- Deeper option: run `HttpRelay` and its `QNetworkAccessManager` on a worker thread. Its interface takes `Json` and gives callbacks, so the move is contained.

**Risk**
- A protocol bump needs the sidecar's compatibility check (ADR 0031).
- Key redaction must still cover chunk boundaries.

**Rust:** later. A Rust relay would need its own TLS and proxy stack and would lose Qt's system proxies. Not worth it now.

---

## AI-7: The agent broker parses each agent line, then re-encodes it to base64 and JSON, and the line framers rescan their buffers

**Where**
- `src/backends/ai_agent_broker.cpp:633-652` (`takeLines`, `joined`), `:879-920` (`write`, `output`)
- `:96-151` (`CodexGuard::fromSidecar` and `fromAgent` parse every line)
- `:181-252` (`AcpGuard` the same)
- `src/backends/ai_mcp_server.cpp`, `readLocal`: `buffer.left(end)` plus `buffer.remove(0, end + 1)` per line
- `src/ai-sidecar/src/agents/codex.ts:126-137` (`Lines.feed`: `this.buffered += chunk.toString("utf8")`, `indexOf("\n")` from 0, `slice` per line)
- `src/ai-sidecar/src/agents/relay.ts:96-101` (base64 decode per notification)

**What happens**
- **Proves.** Each agent stdout read is appended to `fromAgent`. `takeLines` scans from offset 0. The same rescan as AUTO-12 happens for a long line that arrives over many reads. The cap is 64 MiB (`kMaxLineBytes`).
- **Proves.** Each complete line is copied (`sliced`) and then parsed by `api::Json::parse(text.toStdString())`, a second copy, even when the guard only forwards it. The lines are joined again, base64-encoded and wrapped in a `Json` notification, which is dumped twice (AUTO-16).
- **Proves.** In the sidecar, Codex's `Lines.feed`:
  - rebuilds the whole buffer string with `+=` on every chunk;
  - rescans it from the start;
  - copies the remainder with `slice` once per line.

  With k lines in one buffer, that is `O(k × buffer)`.
- **Proves.** `chunk.toString("utf8")` decodes each `Buffer` chunk on its own. A multibyte UTF-8 character split across chunks turns into U+FFFD, which corrupts non-ASCII text. This is a correctness bug, found in passing.
- **Proves.** `McpServer::readLocal` shifts the buffer once per line with `remove(0, …)`, which is `O(k × buffer)` per read.
- How often: per agent stdout read. Codex and ACP agents send a JSON line per delta, so this runs per token.
- What the user sees (infers): extra GUI-thread load while external agents stream. Large tool results, such as `lines.list` answers sent to an agent, are the worst case.

**Evidence**
- **Proves:** the copies and the rescans.
- **Infers:** the bytes. Each agent byte is copied about 6 times on the Qt side and about 4 times in the sidecar.

**Impact:** medium for external agents. The UTF-8 split is a separate correctness bug, low frequency but visible as broken Japanese text.

**Measure**
- Use the fake Codex with a 2 MB tool-result line written in 4 KB pieces. Time `AgentBroker::output`.
- For the UTF-8 bug, write "あ" split across two writes and check the text that arrives.
- Not covered.

**Fix sketch**
- Deeper module, shared with AUTO-12: one `LineFramer` (`feed(bytes) → lines`, remembers its scan offset, compacts once per feed). Use it in the broker, `McpServer`, `AiSidecarHost` and `ProgramPluginLink`.
- Guards parse only lines whose prefix can matter. Codex and ACP replies with a `method` or `id` must be parsed, but a cheap `"method"` substring check can skip most deltas. Any change here needs a security review, because the guard enforces the sandbox policy.
- Sidecar: keep `Buffer` chunks and split on byte 0x0a, as `rpc.ts` `Peer.feed` already does. Decode each complete line once, which also fixes the UTF-8 split.

**Risk**
- The guards are a security boundary (ADR 0029). Skipping a parse must never forward a request the guard would refuse.

**Rust:** yes for `LineFramer`. It is already in PERF-12's scope (#1687), and it is Qt-free and testable byte for byte (`feed(&[u8]) -> Vec<Range>`). The guards stay C++ until `api::Json` moves.

---

## AI-8: A background sidecar update unpacks hundreds of MB on the GUI thread while the user works

**Where**
- `src/backends/ai_sidecar_updater.cpp:46-83` (`gunzip`, up to `kMaxExecutableBytes` = 512 MiB)
- `:85-109` (`unzipBundle`: `zip.fileData(name)` loads each whole entry into memory, up to `kMaxBundleBytes` = 256 MiB)
- `:494-547` (`finishStep`: hash check, unpack, `removeRecursively`, `rename`, all from a `QNetworkReply::finished` slot)
- `:258-279` (`prune`: `removeRecursively` of old runtimes)
- `src/app/ai_features.cpp:408-433` (`startUpdates`: an hourly check, with `stage()` downloading on its own when auto-update is on)

**What happens**
- **Proves.** When the download finishes, the runtime is inflated through 64 KiB buffers in a blocking loop, and the bundle zip is read whole into memory, entry by entry. Both run on the GUI thread, in the reply's slot.
- **Proves.** This is triggered by the hourly background check (`checkMs` = 1 h) whenever auto-update is on and a release is newer, while the user is editing.
- What the user sees (infers): a freeze of up to seconds at a random moment, once per sidecar release. Memory rises by the bundle size during the unzip.

**Evidence**
- **Proves:** the thread and the in-memory zip read.
- **Infers:** the duration. It is `O(runtime size)` inflate plus a disk write, typically about 100 MB for a Bun runtime.

**Impact:** medium. It is rare, but it comes unprompted, while the user works.

**Measure**
- Point `SidecarSource::local` at a local channel holding a real runtime asset. Time `finishStep` and take the RSS peak.
- Not covered.

**Fix sketch**
- Local: run `gunzip`, `unzipBundle`, `rename` and `prune` through `QtConcurrent::run`, and finish on the GUI thread through a watcher. Stream zip entries with `QZipReader::device` if the vendored reader supports it, or keep the cap and accept the memory.

**Risk**
- The rollback and "staged" state machine must not see a half-unpacked folder. The `.part` rename already guards that.

**Rust:** later. Zip and gzip unpacking is Qt-free and can be checked byte for byte, but `zlib` already does the CPU work.

---

## AI-9: On Linux, every keychain call first makes up to four blocking D-Bus round trips

**Where**
- `src/backends/ai_keychain.cpp:36-53` (`keyringReachable`: `activatableServiceNames()` plus up to 3 `isServiceRegistered`, each a `QDBusReply` blocking call)
- `:66-104` (called by `read`, `write` and `remove`)
- Callers that don't cache:
  - `src/backends/ai_mcp_clients.cpp:380-405` (`load`, one read per user MCP server on every `setServers`, so on every MCP settings change and at AI on)
  - `src/backends/ai_signin.cpp:237`, `:269` (`CodexLease` reads on each Codex start and refresh)
  - `src/app/plugin_secrets.cpp:41`

**What happens**
- **Proves.** Before each QtKeychain job, the store asks the session bus synchronously whether a secrets service exists. `activatableServiceNames` returns the whole list of activatable names.
- **Proves.** `Providers::readKey` and `SearchKeys::read` cache their keys. MCP secrets and Codex reads don't.
- What the user sees (infers): a short stall per call, longer when the bus is busy or a service is slow to answer. With 10 MCP servers, a settings change makes 10 to 40 round trips.

**Evidence**
- **Proves:** the blocking calls and the call sites.
- **Infers:** the latency. A local D-Bus round trip is usually small, but it is unbounded when a peer hangs, and `QDBusReply` waits up to its 25 s default.

**Impact:** low. It becomes visible only with many MCP servers or a sick bus.

**Measure**
- On Linux, configure 10 MCP servers, toggle one, and time `McpClients::load` with `dbus-monitor` running.
- Not covered.

**Fix sketch**
- Local: compute `keyringReachable()` once per session and store the result. Recheck only after an `Unavailable` result, or on a `NameOwnerChanged` signal.

**Risk**
- A keyring started after the app would still be noticed through the recheck-on-failure path.

**Rust:** no.

---

## AI-10: Every download progress event re-reads the updater state from disk several times

**Where**
- `src/app/ai_settings.cpp:1103-1110` (each `progress` → `componentsChanged`)
- `:1134-1166` (`components()` → `versionProperties()` → `runnable()` → `current()`; then `staged()`; then `sidecarVersion()` → `runnable()` again)
- `src/backends/ai_sidecar_updater.cpp:179-215` (`current()` = `usable()` + `installation()`; each `installation()` reads `release.json` and stats two files)

**What happens**
- **Proves.** `current()` calls `installation()` twice: once through `usable()` and once to return the value. `components()` reaches it 3 times, and `staged()` reaches it twice more. That is about 8 reads and parses of `release.json` plus about 16 `stat` calls per `components()`.
- **Proves.** `progress` is emitted once per `readyRead` of the download, and each one emits `componentsChanged`. Settings › AI reads `components` from one property, `SettingsAiPage.qml:26`.
- What the user sees (infers): a little extra disk I/O per network chunk while Settings › AI is open during a download. It is small, but it runs for the whole download.

**Impact:** low.

**Measure:** Count `installation()` calls during a 100 MB staged download with Settings › AI open.

**Fix sketch:** Local. Cache `installation(version)` in the updater by version and drop the cache in `save()` and `prune()`. Throttle `progress` to about 10 Hz.

**Risk:** none known.

**Rust:** no.

---

## AI-11: The `lines` resource and the sub-agent estimate copy the whole Document per call

**Where**
- `src/ai-sidecar/src/mcp/resources.ts:111-123` (`hikari://documents/N/lines`: every page of 5,000 Lines through `lines.list`, concatenated, then `JSON.stringify` of all of it at `:90`)
- `src/backends/ai_mcp_server.cpp`, `relay`: the line becomes a `std::string` inside `Json` params and the reply is parsed back
- `src/app/agent_controller.cpp:252-273` (`w.scopeChars`: a `lines.list` call with `limit 5000` and the text field, only to add up `text.size()`)
- `src/backends/ai_agent_tasks.cpp:524-525` (called on each `agent_delegate` cost estimate)

**What happens**
- **Proves.** The MCP server is a thin pipe: one JSON-RPC line goes into one `_hikari/mcp.message` request. It does not snapshot the Document. The copies are in what the calls ask for.
- **Proves.** A `resources/read` of the `lines` resource fetches every Line. Each page is built as `api::Json` on the GUI thread, dumped (twice, AUTO-16), parsed in the sidecar, stringified into the resource text, then stringified again inside the JSON-RPC reply, which escapes the quotes a second time. Qt parses the reply line and writes it to the socket. That is about 6 full copies, 3 of them on the GUI thread.
- **Proves.** `scopeChars` builds the `Json` for up to 5,000 Lines to count characters, per estimate.
- How often: per resource read, which external MCP clients may do on every turn, and per `agent_delegate`.
- What the user sees (infers): an external agent that reads the Document resource causes a hitch that grows with file size.

**Impact:** medium for MCP users, low otherwise.

**Measure**
- Use a 5,000-Line file. Time a `resources/read` of `hikari://documents/1/lines` from `test/mcp/server.test.ts`-style client against the app, and the GUI-thread share.
- Not covered.

**Fix sketch**
- Local: `scopeChars` sums the text sizes from `core::Document` directly, with no API round trip.
- Local: the resource returns the first page plus a "use `lines_list` with offset" note, or the MCP server streams pages. That is a behaviour change for MCP clients, so it is an owner call.

**Risk:** the MCP resource contract (`resources.ts`). External clients may expect the whole Document.

**Rust:** no.

---

## AI-12: The sidecar recomputes the token estimate from the whole history several times per request

**Where**
- `src/ai-sidecar/src/agent/session.ts:311-328` (`definitions()` runs `JSON.stringify(tool.inputSchema)` for every tool on each call; `chars()` and `estimate()` call it)
- `:212`, `:226`, `:228` (`dueForCompaction`, `chars` and `request` each call `definitions()`; the first two also walk the whole history with `messageChars`)
- `:303-309` (`kindOf`: `this.tools.list(true).find` per tool call)
- `src/ai-sidecar/src/agent/compaction.ts`: `keptRanges`, `clearedResults` and `tasks` call `JSON.parse` on every `agent_delegate` result, `withStubs` copies, and `applyCompaction` spreads

**What happens**
- **Proves.** Per model request, the history is walked at least twice and every tool schema is stringified 3 times. A compaction pass adds `withStubs` and `applyCompaction` copies and an `estimate()` on each copy.
- **Proves.** `apply` does `this.history.splice(0, n, ...array)`. Spreading a very large array into call arguments can throw `RangeError` in JavaScriptCore past its argument limit. This is inferred for histories of tens of thousands of messages.
- How often: per request, up to 64 per turn.
- What the user sees (infers): little. This runs in the sidecar, off the GUI thread, but it adds latency per step on very long threads.

**Impact:** low.

**Measure:** `bun test test/agent/compaction.test.ts`-style harness with a 5,000-message history. Time `run` per request, excluding `complete`.

**Fix sketch:**
- Local: cache `definitions()` until the tool list changes.
- Local: keep a running `messageChars` total that `keep` and `apply` update.
- Local: replace the spread with `this.history.length = 0; for (...) push`.

**Risk:** none. The estimate stays byte-equal.

**Rust:** no. The sidecar is TypeScript by ADR 0026.

---

## AI-13: Killing agents waits up to 2 s each, one at a time, on the GUI thread

**Where**
- `src/backends/ai_agent_broker.cpp:617-631` (`Running::kill`: SIGKILL to the group, then `process->kill()` and `waitForFinished(2000)`)
- `:942-971` (`killAgent`, `killAll`: a loop)
- `src/backends/ai_agent_cli.cpp:441-447` (`~AgentUpdate`)

**What happens**
- **Proves.** Each kill can block for 2 s. `killAll` runs when the sidecar is lost, refused, finished or stopped, and on replace. It does the agents one after another, up to `kMaxRunning`.
- What the user sees (infers): usually nothing, because SIGKILL ends the process fast. A process stuck in the kernel (D state, a network file system) freezes the GUI for 2 s per agent.

**Impact:** low.

**Fix sketch:** Local. Send the kills first, then wait without blocking (`finished` → `deleteLater`), as `replaceHost` already does for the sidecar.

**Risk:** the `after()` lease release must still run once per agent.

**Rust:** no.

---

## AI-14: Polling timers

**Where**
- `src/backends/ai_antigravity.cpp:197-198`, `:278-285`: during an Antigravity sign-in, the token file is read and parsed as JSON every 200 ms.
- `src/app/ai_features.cpp:79-82`: `checkMs` 1 h, `pollMs` 5 s, `idleMs` 2 min.
- `src/backends/ai_signin.cpp:567-592`: the device-code poll at the provider's interval.

**What happens**
- **Proves.** The 5 s `pollTimer` runs only after an update is staged and stops once it switches.
- **Proves.** The 200 ms poll runs only during an open sign-in, bounded by `m_timeout`.
- **Proves.** No timer runs while AI is off, because `m_live` holds every timer.
- What the user sees: nothing measurable.

**Impact:** low. It is listed for completeness. A file watcher could replace the 200 ms poll, but it isn't worth it.

**Rust:** no.

---

## AI-15: The review rescans the whole Document for each pending item, on every commit

**Where**
- `src/application/ai_review.cpp:20-34` (`findLine`, `nextOf`: linear scans)
- `:171-198` (`Snapshot::of`: `findLine` per item, plus `nextOf` per moved item)
- `:232-254` (`liveItems`: every item of every Change for the Document; `keyOf` builds a `std::string` per item twice)
- `:459-470` (`pending`), `:473-482` (`pendingLines`), `:506-516` (`editedSince` runs `pending` again)
- `src/app/review_controller.cpp:118-172` (`refreshed`: `pending` for every reviewed Document)
- `src/app/application.cpp:2819-2820` (`refreshed` runs on every `refreshViews`, so on every commit; APP-3)

**What happens**
- **Proves.** `Snapshot` holds one `lines()` vector. That is fine, but `of(item)` then runs `findLine(m_lines, id)`, an `O(L)` scan, for each Line item.
- **Proves.** `liveItems` walks every item that isn't settled, across all Changes on the Document. Items stay in `m_changes` until kept, undone or forgotten. A long agent session that leaves its edits unreviewed piles them up.
- **Proves.** `ReviewController::refreshed` calls `pending` per reviewed Document on every `refreshViews`, so on every commit, whether or not AI touched anything. `editedSince(change, item)` and `lineEditedSince()` run `pending` again for each QML call.
- How often: per commit, about `O(P × L)`, where P is the number of pending items and L the Document's Lines.
- What the user sees (infers): after an agent rewrote a 2,000-Line episode, each Enter in the grid costs about 4·10⁶ compares until the user keeps or undoes the review.

**Evidence**
- **Proves:** the scans and the call chain.
- **Infers:** the size. It is `P × L` pointer compares per commit, plus `2P` small string allocations.

**Impact:** medium. It stays hidden until a big AI edit is left unreviewed, then every edit pays for it.

**Measure**
- Use a 2,000-Line file. Run `document.apply` through the fake sidecar to change all Lines, and don't keep them.
- Then commit 50 single-Line edits. Time `ReviewController::refreshed` per commit.
- Not covered in `tests/perf`.

**Fix sketch**
- Local: build `absl::flat_hash_map<id, index>` once in the `Snapshot` constructor and use it in `of()` and `nextOf()`. `liveItems` keys on `(kind, id)` instead of a string.
- Local: skip `refreshed()` when the reviewed Documents' revisions haven't moved.
- Deeper: the same `Document` id index as AI-1.

**Risk**
- "Edited since" must give the same answer. A byte-for-byte comparison of `pending()` before and after the change on the review test fixtures covers it.
- It overlaps APP-3 (the `refreshViews` fan-out) and PERF-4 (#1679, change records). With PERF-4's change feed, `refreshed()` can skip Documents with no new change.

**Rust:** later. `AiReview` is Qt-free and moves with the Rust Document in PERF-1 (#1676), because it holds `LineRecord`s.

---

## AI-16: Each reviewed AI write copies the whole Document and keeps each changed Line twice

**Where**
- `src/api/write_operations.cpp:474-496` (`before = session.document()`, a full Document copy before each reviewed `document.apply`)
- `src/api/effects_operations.cpp:328`, `src/api/karaoke_operations.cpp:445` (the same pattern)
- `src/application/ai_review.cpp:96-120` (`diff`: two `lines()` vectors, a hash map, `movedLines`'s LIS, and a full `LineRecord` copy for `before` and `after` per changed Line)
- `src/application/include/hikari/application/ai_review.h:25-49` (`Item` holds two `optional<LineRecord>`)

**What happens**
- **Proves.** Every reviewed write copies the whole Document, then diffs the copy against the result. That is `O(L)` copy and `O(L log L)` diff per write, even for a one-Line edit.
- **Proves.** Every changed Line is stored twice, before and after, in the Change. Nothing prunes Changes except keep, undo or closing the Document (`forget`).
- How often: per AI edit. An agent turn can make many `document.apply` calls, each a separate Change.
- What the user sees (infers): each agent edit on a big file costs a Document copy on the GUI thread. RSS grows with every AI edit left in the review.

**Evidence**
- **Proves:** the copy and the storage.
- **Infers:** the size. Memory per Change is `2 × Σ size of changed Lines`. Time per write is about one Document copy.

**Impact:** medium. It is per AI write and lasts until the review is settled.

**Measure:** heaptrack over 30 `document.apply` calls of 50 Lines each on a 5,000-Line file. Time `write_operations` apply from the request to the reply. Not covered.

**Fix sketch**
- Local: the command knows `touches` and `inserted`, so record before and after for those Lines only. Take the before copies of only those Lines inside `command.apply`, and skip the whole-Document copy and the full diff.
- Deeper: CORE-1's shared Lines (PERF-1, #1676) would make the before copy cheap without changing `AiReview`.

**Risk**
- The diff also catches style and Script Info changes and moves. A touched-only path must still record those. Keep the full diff as the fallback when a command reports style or info changes.
- It collides with PERF-1 (#1676). If shared Lines land first, only the diff cost is left.

**Rust:** later, with PERF-1. Once Lines are shared copy-on-write, `before` costs a pointer copy.

---

## Checked, no finding

- **Does the sidecar start when AI is off?** No.
  - `AiFeatures::apply` builds `Live` only when `ai.off` is false.
  - `sidecarForAction` returns `nullptr` until a provider is enabled or drafting is on.
  - `sidecarForMcp` and the agent host build the host only on the first MCP connection or the first agent action.
  - This matches ADR 0026, "It starts on the first AI action after a provider or agent exists".
- **Startup work with AI off:** `settleOffDefault` builds an `AiSidecarUpdater` once, which reads `state.json` and `release.json`, and loads the provider config. Both are small reads, once.
- **Startup work with AI on:** no sidecar starts. The work is AI-4's thread load, and one keychain read per user MCP server (AI-9).
- **Sidecar stdio framing (`rpc.ts` `Peer.feed`):** bounded by `maxMessageBytes`. It keeps chunk views and concatenates once per line. Per-byte JS scanning is slower than `indexOf(0x0a)`, but it is linear. The outstanding-bytes limits are enforced both ways.
- **The Codex `Lines` buffer in the sidecar** has no limit of its own. Qt's broker caps Codex lines at 64 MiB (`kMaxLineBytes`) before they reach it.
- **`Providers::readKey` and `SearchKeys::read`** cache keys in memory after the first read.
- **Sign-in (`ai_signin.cpp`)** is asynchronous: QNAM plus `QTimer::singleShot` waits. Nothing blocks except AI-9's keychain probe.
- **`HttpRelay::Redactor`** holds back at most `key.size() - 1` bytes. Its per-chunk `endsWith` loop is `O(key length²)`, which is tiny.

---

## Design: shallow modules whose cost spreads, and deeper ones that would hold the fix

- **`Document::lines()` with linear `lineOf` and `rowOf` (AI-1).**
  - The interface is shallow: it hands every caller a fresh vector, so each caller pays `O(L)` per lookup. The inline AI controller, the review and the agent tasks each have their own scan helper.
  - A deeper `core::Document` interface, `row(LineId)` and `line(LineId)` backed by a cached index dropped on structural edits, would put the fix in one place. It would also give leverage to the grid and the review.
- **Agent discovery (AI-2).**
  - `findAgentCli` is a free function that every getter calls. The cost spreads to every caller and every binding.
  - An `AgentCatalog` module with `found`, `acp`, `refresh` and `changed`, filled on a worker, gives locality. Discovery rules, shim resolution and sandbox refusals live in one place, and the seam is its interface. `AiFeatures::Ports::agentOnPath` and `acpCli` become adapters over it.
- **`ThreadStore` (AI-3, AI-4).**
  - It saves and loads whole threads, and `AgentThreads` calls `save` from 29 places.
  - A deeper store with `markDirty(id)`, `flush()`, an index for the list, and lazy bodies hides batching, the worker and retention behind one seam. `AgentThreads` stops caring when bytes hit the disk.
- **JSON-lines framing (AI-7, AUTO-12).**
  - At least four hand-written framers (broker, MCP server, sidecar host, program link) plus `codex.ts`.
  - One `LineFramer` adapter fixes the rescan everywhere.

---

## Open cards checked for collisions

- **beta.8 (`gh issue list --milestone v0.1.0-beta.8`):** no AI card. Nothing collides.
- **beta.9:** #1668 Accounts (sign-in and sync). It will add keychain entries and sign-in flows. AI-9's cached `keyringReachable` should land first, so the new sign-ins don't add more blocking D-Bus calls.
- **beta.7 perf cards:**
  - PERF-12 (#1687) already has "Agent streaming", "`LineFramer`", "Sidecar single dump" and "Parallel shutdown waits" (AUTO-11, AUTO-12, AUTO-16, AUTO-17). AI-5, AI-7 and AI-13 extend those items and belong in the same card.
  - PERF-1 (#1676), the id index and shared Lines, gives AI-1, AI-15 and AI-16 their deeper fix.
  - PERF-4 (#1679), the change feed, and APP-3 hold the `refreshViews` fan-out that AI-1's `refreshed` and AI-15 hang off.
  - PERF-14 (#1689), the Rust file writer and TaskPool, is the place for AI-3's batched thread saves and AI-8's off-thread unpack.
  - There is no perf card for AI-2, AI-4, AI-6, AI-9, AI-10 or AI-11 yet. They need a new card ("PERF-16: Hikari AI") or a slot in PERF-12.

## Area map

All 137 files in `gaps/AI.txt` are counted below.

| Module | Files | Coverage |
|---|---|---|
| Backends: agent broker, agent CLI, agent tasks, detail | 4 + 2 headers | read |
| Backends: HTTP relay, requests | 2 + 2 headers | relay read; requests read for loops and dumps |
| Backends: MCP server, bridge, clients, plugin tools | 4 + 4 headers | server read; clients `load`, `setServers`, `registerStdio` read; bridge and plugin tools read for I/O and loops |
| Backends: keychain, Windows file key store, config store, CA bundle | 4 + 4 headers | keychain read; others read for I/O |
| Backends: sign-in, Antigravity, channel, private pipe | 5 + 3 headers | timers, polls and keychain calls read; the OAuth and pipe protocol bodies skimmed |
| Backends: sidecar updater | 1 + header | read |
| Backends: inline run, translation run | 2 + 2 headers | read |
| App: features, MCP, settings, ACP settings, MCP servers, plugins, scripts | 7 + 7 headers | `ai_features`, `ai_mcp` read; `ai_settings` components and agents read; `ai_mcp_servers` `servers()` read; the rest read for I/O and loops |
| Application: inline, providers, review, review files, project keys | 5 + 4 headers | `ai_review.cpp` diff, snapshot and pending read; `ai_providers` key cache read; `ai_inline` interface read; `ai_review_files` covered by TOOLS-5 |
| UI C++: cited answer, code spans | 4 | read |
| QML | 9 | `AgentPanel` timeline, thread list and answer read; `InlineAiBox`, `InlineAiBar`, `InlineAiMenu`, `ProjectAiKeysPage` bindings and timers read; `AgentPanelOff`, `HomeAiCard`, `ModelPicker`, `TranslationRunState` read (small, static) |
| Sidecar source | 20 | `stdio.ts`, `relay.ts` (both), `resources.ts`, `codex.ts`, `acp.ts`, `claude.ts` stream paths, `sdks.ts`, `png.ts`, `images.ts`, `tasks.ts`, `web.ts`, `honya.ts` read; the providers read for stream loops; `api.gen.ts` is generated types |
| Sidecar tests, fixtures, tools | 47 + `tools/gen-api.ts` | listed only; test code, not shipped |
| Outside the list, read for context | `agent_controller.cpp`, `inline_ai_controller.cpp`, `review_controller.cpp`, `ai_agent.cpp` (parts), `session.ts`, `compaction.ts`, `rpc.ts`, `write_operations.cpp`, ADRs 0026 and 0029, #1311, #1676, #1687, #1689 | read in part |

## Only skimmed

- All 47 files under `src/ai-sidecar/test/`, the fixtures and `tools/gen-api.ts`. They are test and build code and don't ship.
- `src/ai-sidecar/src/tools/api.gen.ts` (2,135 lines of generated types).
- The provider stream loops in `anthropic.ts`, `openai.ts`, `gemini.ts`: read only for per-event work.
  - `structuredClone` per Anthropic content block is small.
  - Gemini's `tapped` keeps only an incomplete line in `pending`, so it is bounded.
  - The collector appends text with `+=`, which is linear in JSC's rope strings.
- `ai_signin.cpp` and `ai_antigravity.cpp` OAuth bodies, `ai_private_pipe_windows.cpp`, `ai_file_key_store_windows.cpp` (DPAPI, one small file per read), `ai_channel.cpp` (manifest parse, once per check).
- `honya.ts` and `translate/pipeline.ts`: the chunking and the per-chunk glossary scoping are linear. Read for loops only.

## Top 5

1. **AI-1 (high):** a translation or inline run rescans the whole Document per Line, and again per finished Line: `O(N²·L)` on the GUI thread.
2. **AI-2 (high):** agent discovery runs inside QML getters, with PATH scans and blocking `mise which` calls of up to 3 s, per chunk and per settings change.
3. **AI-3 (high):** every tool call rewrites the whole thread file synchronously on the GUI thread.
4. **AI-6 (medium):** every model request sends the whole conversation through the GUI thread, encoded about six times.
5. **AI-15 (medium):** unreviewed AI edits make every later commit scan the Document once per pending item.

## Rust verdict for the area

**C++ side**
- Most of it is Qt glue: `QProcess`, QNAM, `QLocalServer`, `QTimer` and the QML controllers. #1311 Q1071 keeps code that talks to Qt in C++ until the cxx-qt fork passes.
- The costs found come from missing indexes, missing batching, missing caches and work on the wrong thread. Rust fixes none of them by itself.
- By #1311 Q1070, a module moves when it is reworked. These are the modules that would be reworked here:
  - **Moves to Rust now:**
    - `LineFramer` (AI-7), already in PERF-12.
    - The `ThreadStore` rework (AI-3, AI-4), on PERF-14's Rust writer, with v1 thread files as the byte oracle.
    - An `AgentCatalog` (AI-2), Qt-free discovery on the TaskPool.
  - **Moves later, with PERF-1:** `AiReview` (AI-15, AI-16), because it holds `LineRecord`s and follows the Rust Document. Also `application/ai_inline.cpp`'s mask, unmask and prompt building. That code is Qt-free and checkable byte for byte, but it isn't hot.
  - **Stays C++ (small fixes, per Q1070):**
    - `AiFeatures`, `AiSettings` and `AgentController`;
    - `HttpRelay` (it needs Qt's proxies and TLS);
    - `AgentBroker` and its guards (until `api::Json` moves);
    - the keychain (QtKeychain);
    - the updater (local fixes; the unpack goes to the TaskPool).
- The cxx seams are plain byte and struct bridges:
  - `LineFramer::feed(&[u8]) -> Vec<(usize, usize)>`;
  - `ThreadStore::{save(id, &[u8]), load_index() -> Vec<ThreadMeta>, load(id) -> Vec<u8>}`;
  - `AgentCatalog::scan(path_env, names) -> Vec<AgentFound>`.
- `unsafe` stays in the bridge crate. The tests move with the code: `ai_agent` store tests, and the `ai_agent_cli` discovery tests.

**Sidecar**
- The sidecar is TypeScript on Bun by ADR 0026. It uses the official provider SDKs (`openai`, `@anthropic-ai/sdk`, `@google/genai`) and the Claude Agent SDK, which have no Rust equivalents of the same standing. It also runs in its own sandbox (ADR 0029).
- The #1311 rule is about the C++ app, and its ADR (Q1076) lists what stays non-Rust. The rule should not cover the sidecar. The new ADR should name the sidecar as TypeScript by ADR 0026, so nobody reads the rule as a mandate to port it.
- The sidecar's costs (AI-5, AI-6, AI-7, AI-12) are local TypeScript fixes.
