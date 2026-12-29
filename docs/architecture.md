# Hikari-owned application architecture

HikariSub is a Rust workspace on GPUI ([ADR 0040](adr/0040-the-app-is-rust-on-gpui.md)). HikariSub legacy's wx tree is reference material; it is not the core or a library to wrap.

## Crates

Every crate under `src/` names its layer in `[package.metadata.hikari]`, and `tools/rust/check-layers.py` checks the dependencies between them.

| Layer | Holds | Boundary |
| --- | --- | --- |
| L0 | Logic without GPUI: the Document and its edits (`ass`, `document`, `editor-core`), `hss`, the [Hikari API](api.md) (`api`), settings, media, AI (`ai`), and the seams the other layers meet at (`seams`) | Depends only on L0 |
| L1 | Native libraries and the operating system: `ffms2`, `libass`, `luajit`, `hunspell`, `mecab`, `pcre2`, `os-hooks` | L0 and L1, no GPUI |
| L2 | The GPUI framework: `theme`, `a11y`, `dock`, `shell` | L0 and the L2 crates the checker lists |
| L3 | Panels, dialogs and settings pages, such as `panel-grid`, `editor` and `ai-ui` | Observes application state and submits commands; holds no second Document |
| L4 | The programs: `app`, `lua-helper` and `plugin-host` | `app` constructs and wires the services; no crate depends on a program |

The AI sidecar (`src/ai-sidecar`) is TypeScript on Bun and runs as a separate process; see [AI](#ai).

## AI

[ADR 0026](adr/0026-hikari-ai-runs-in-a-typescript-sidecar-on-bun.md) splits Hikari AI in two:

- **The sidecar** (`src/ai-sidecar`, TypeScript on Bun 1.4) makes the provider requests and runs the agent loop. It is a runtime per platform and one bundle, downloaded and updated on their own and never part of the packages ([ADR 0031](adr/0031-the-ai-sidecar-updates-on-its-own.md)).
- **The app** keeps the UI, the Hikari API, the staged review, the AI settings and the keys (the system's credential store). It also makes the sidecar's network requests and starts its agent CLIs ([ADR 0029](adr/0029-the-ai-sidecar-runs-in-an-os-sandbox.md)).

The pieces in the `hikari-ai` crate (`src/ai/src`):

- **`AiFeatures`** (`features.rs`) is the only place that builds AI objects. It reads `ai.off`, the "Turn off all AI features" switch, before anything else. The switch is on by default; `settle_off_default` runs first and keeps AI on for a profile that never set it but has the AI component or a provider ([Settings › AI](ai-settings.md#turn-off-all-ai-features)). With it on, no key store, config store, `Providers`, `AiRequests` or sidecar host exists, so nothing reads the keychain, downloads, starts or listens. Turning the switch on builds them on demand; turning it off destroys them and stops the sidecar. [Settings › AI](ai-settings.md) works only through what it built.
- **`AiSidecarHost`** (`sidecar_host.rs`) starts the sidecar on the first AI action once a provider exists, never at startup or when Settings opens. It starts it with an allowlisted environment (no `*_API_KEY`, `*_BASE_URL`, `ANTHROPIC_*`, `OPENAI_*`, `GEMINI_*`, `GOOGLE_*`, `OTEL_*` or `NODE_OPTIONS`), in `<user folder>/ai/work`, in its own process group on Linux and a kill-on-close job object on Windows. Shutdown closes stdin, waits 3 s, then kills the tree.
  - It starts the sidecar under a `SandboxProfile` (`src/seams/src/sandbox.rs`), which `hikari-os-hooks` applies: Landlock and seccomp on Linux, an AppContainer on Windows. The sidecar may read its runtime and bundle folders and write only its work folder, and it has no network. `sandbox_coverage()` says what didn't apply on this system.
  - `handle(method, handler)` lets other objects answer the sidecar's requests.
- **`HttpRelay`** (`http_relay.rs`) answers `_hikari/http.request`. It sends the request only to a known target (today a provider's base URL), puts the keychain key where the request has the `hikari-key` placeholder, and streams the answer back with the key masked.
- **`AgentBroker`** (`broker.rs`) answers `_hikari/agent.*`. It starts the `claude` or `codex` the app found on `PATH`, each in its own sandbox, checks Claude's arguments, guards Codex's JSON-RPC, and relays their stdio.
- **`McpClients`** (`mcp_clients.rs`) runs the [MCP servers the user added](ai-mcp-clients.md) for the agent: it starts stdio servers unsandboxed, relays HTTP ones with their secrets, reads their hints from the servers' own answers, and admits each tool call through the thread's gate.
- **`AiMcp`** (`features.rs`) runs the [MCP server](ai-mcp.md) while AI is on and `ai.mcp.server` is on. It starts the sidecar on the first MCP message, with or without a provider.
- **`AiSidecarUpdater`** (`updater.rs`) keeps `<user folder>/ai/sidecar/`: the runtimes, the bundles and `state.json`. It reads the signed `ai-channel` manifest, picks the newest release this app runs, and downloads it in the app, never in the sidecar. It checks each file's size and SHA-256 and deletes one that fails. `AiFeatures` checks hourly, switches a staged sidecar in once nothing has been busy for 2 minutes, and rolls back one that fails `initialize` or crashes twice in 10 minutes.

**The link** is JSON-RPC 2.0, one message per line on the sidecar's stdin and stdout, with requests both ways:

- `initialize` carries the protocol major (`SIDECAR_PROTOCOL_VERSION`, 1), HA1's `API_VERSION`, the build id and the app's HA1 reference, from which the sidecar offers its [AI tools](ai-tools.md). The answer gives the sidecar's version, its `requiredApiVersion` and its package versions. The app refuses a sidecar with another protocol major or a required API newer than its own, and it isn't restarted until the store changes.
- `$/cancel_request {requestId}` cancels a request, which still gets exactly one response, with code -32800.
- `_hikari/api.call {operation, params}` runs `Api::call` under the sidecar's `Caller`. An HA1 error comes back as code -32000, with HA1's code in `data.code`.
- `_hikari/http.request {stream, target, method, url, headers, body}` is every request the sidecar sends out. The app answers with `_hikari/http.response` and `_hikari/http.data` notifications, then `{}`. A target is a provider, the chosen search service, or `npm`, the read-only registry the [Claude Agent SDK](ai-external-agents.md) is fetched from.
- `_hikari/agent.start {process, agent, args, env}`, `.write`, `.closeInput` and `.kill` run an agent CLI through the app, which sends `_hikari/agent.output` and `_hikari/agent.exit` back. A `session/new` with `agent` runs the thread on that agent ([External agents](ai-external-agents.md)).
- `_hikari/mcp.message` and `_hikari/mcp.closed` relay HikariSub's MCP server: the app listens, the sidecar speaks MCP, and an `_hikari/api.call` marked `mcp` runs as that connection's caller ([MCP server](ai-mcp.md)).
- `_hikari/mcpServers.set`, `.status` and `.admit` run the user's MCP servers for the agent ([MCP servers](ai-mcp-clients.md#the-link)).
- The limits are `HelperHost`'s: 64 outstanding requests, 16 MiB outstanding and 64 MiB per message.

The ACP session methods and the other `_hikari/*` methods in the ADR are declared in `src/ai-sidecar/src/protocol.ts`. Until their cards land they answer "not implemented".

**Crashes.** An exit, a stdout line that isn't JSON-RPC, or no `initialize` answer within 10 s counts as a crash. Requests in flight fail with `SidecarLost`, and the next request restarts the sidecar after a backoff that doubles from 0.5 s. After three crashes in a minute the host stops and keeps the newest 64 KiB of stderr to show.

## State and command ownership

Each open document has one authoritative content state. A UI projection can cache presentation data, but writes pass through an application command and the core's invariants. The accepted [document model](document-model.md) uses ordered source-preserving records and stable Line IDs through edits and undo; IDs are not serialized ASS row numbers. [Time semantics](time-semantics.md) defines distinct document times, deltas, frame indices and rational media timestamps.

An action has a stable identity, user-facing metadata, enabled state and explicit scope. Menus, toolbar buttons, shortcuts and automation entry points route through the same command boundary where they represent the same operation. Focus selects an input context; it must not silently turn a protected comparison reference into the editing target. The shortcut-conflict policy and complete legacy action mapping remain settings/hotkey design work.

Application services own document transactions and undo history. Native text input may own an in-progress draft, but it must reconcile with document commands through a specified commit/cancel boundary. The [ASS editor prototype](https://github.com/altqx/hikari/issues/28) does not yet settle that boundary. Mutating Lua macros and bulk timing/style operations must eventually participate in the same document transaction policy.

Workers return results tagged to their request/document revision; the application decides whether they are still applicable before updating state. Each backend contract must specify cancellation, errors, resource ownership, callback thread and shutdown ordering. This establishes the required contract fields, not a chosen worker pool, threading framework or A/V clock.

The accepted [backend contract](backends.md) now supplies the value/capability/generation, owned-buffer and native-owner boundaries, including isolated FFMS2 qualification first and distinct decode/presentation/device-drain evidence. It refines this foundation without approving the still-pending draft, history, lifecycle or Lua API policies.
