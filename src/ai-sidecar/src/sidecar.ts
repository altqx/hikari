import { retryingStaleInScope } from "./agent/scope";
import { AgentSessions, whileTurnRuns } from "./agent/session";
import { TaskTools } from "./agent/tasks";
import { AcpSession } from "./agents/acp";
import { ClaudeSession } from "./agents/claude";
import { CodexSession } from "./agents/codex";
import { AgentRelay } from "./agents/relay";
import { type ClaudeAgentSdk, loadClaudeAgentSdk } from "./agents/vendor";
import { connector, mcpAgent, McpClients } from "./mcp/client";
import { McpServer, type ServerInfo } from "./mcp/server";
import { ErrorCode, kProtocolVersion, kRequiredApiVersion, Method, type AgentModeId, type ApiCallParams, type InitializeParams,
    type InitializeResult, type McpClosedParams, type McpMessageParams, type McpServerConfig, type McpServersSetParams, type McpMessageResult, type McpVia,
    type SessionCloseParams, type SessionCompactParams, type SessionIdParams, type SessionModel, type SessionModelsResult, type SessionNewParams, type SessionPromptParams, type SessionSteerParams,
    type ToolCallKind, type ToolsCallParams, type ToolsListParams, type UiFocusParams } from "./protocol";
import { ProviderError } from "./providers/errors";
import { LinkRelay, type Relay, relayFetch } from "./providers/relay";
import { kSchemas } from "./providers/schema";
import { checked, InvalidParams, ProviderService, type ServiceOptions } from "./providers/service";
import type { SearchService, UpdateParams } from "./providers/types";
import { Peer, RpcError } from "./rpc";
import type { OperationName, Operations } from "./tools/api.gen";
import { kReadSkillTool, Skills } from "./skills/skills";
import { appWorkerTurns, SwarmManager, SwarmTools, type SwarmUse, type SwarmCommand, type SwarmRuntime } from "./swarm";
import { Catalogue, kCatalogue, type Reference } from "./tools/catalogue";
import { FocusHintEmitter } from "./tools/focus";
import { ToolSet, type HikariCalls, type ToolSource } from "./tools/toolset";
import { checkedPluginTools, PluginTools } from "./tools/plugins";
import { WebSearch, whileOn } from "./tools/web";
import { checkedTranslate, translate } from "./translate/run";

const kChannelPrefix = "channel:";

/** A sub-agent's calls retry a stale write inside its scope. */
export function sessionCalls(calls: HikariCalls, params: SessionNewParams | undefined): HikariCalls {
    const task = params?.task;
    const scope = task?.scope ?? task?.swarm?.scope;
    return scope ? retryingStaleInScope(calls, scope) : calls;
}

export interface Build {
    buildId: string;
    hikariApiVersion: number;
    version: string;
    /** The bundled packages' versions. */
    packages: Record<string, string>;
}

function isReference(value: unknown): value is Reference {
    if (typeof value !== "object" || value === null)
        return false;
    const { operations, $defs } = value as Partial<Reference>;
    return Array.isArray(operations) && operations.every((op) => typeof op?.name === "string" && typeof op.params === "object")
        && typeof $defs === "object" && $defs !== null;
}

/** Hikari's tools: every call goes into HA1's `Api::call` in Qt. */
export class HikariApi implements HikariCalls {
    constructor(private readonly peer: Peer, private readonly via?: () => McpVia, private readonly session?: string) {}

    call<O extends OperationName>(operation: O, params?: Operations[O]["params"], signal?: AbortSignal): Promise<Operations[O]["result"]> {
        const body: ApiCallParams = params === undefined ? { operation } : { operation, params };
        if (this.via)
            body.mcp = this.via();
        if (this.session !== undefined)
            body.session = this.session;
        return this.peer.request(Method.apiCall, body, signal) as Promise<Operations[O]["result"]>;
    }
}

function isObject(value: unknown): value is Record<string, unknown> {
    return typeof value === "object" && value !== null && !Array.isArray(value);
}

function isSessionModel(value: unknown): boolean {
    return isObject(value) && typeof value.providerId === "string" && typeof value.model === "string";
}

function sessionId(method: string, params: unknown): string {
    const id = isObject(params) ? params.sessionId : undefined;
    if (typeof id !== "string" || id.length === 0)
        throw new RpcError(ErrorCode.invalidParams, `${method} needs a sessionId`);
    return id;
}

function isTask(value: unknown): boolean {
    if (!isObject(value) || typeof value.parent !== "string" || typeof value.taskId !== "string")
        return false;
    if (isObject(value.swarm))
        return typeof value.swarm.swarmId === "string" && typeof value.swarm.worker === "string" && isObject(value.swarm.scope);
    if (!isObject(value.scope))
        return false;
    const { document, lines } = value.scope;
    return typeof document === "number" && (lines === undefined
        || (Array.isArray(lines) && lines.every((line) => typeof line === "number")));
}

function isAgentMode(value: unknown): value is AgentModeId {
    return value === "manual" || value === "auto" || value === "full";
}

function checkedNew(params: unknown): SessionNewParams {
    sessionId(Method.sessionNew, params);
    const p = params as Record<string, unknown>;
    if (!isSessionModel(p.model))
        throw new RpcError(ErrorCode.invalidParams, "session/new needs a model with a providerId and a model");
    if (p.history !== undefined && !Array.isArray(p.history))
        throw new RpcError(ErrorCode.invalidParams, "session/new's history is a list of messages");
    if (p.agent !== undefined && typeof p.agent !== "string")
        throw new RpcError(ErrorCode.invalidParams, "session/new's agent is a name");
    if (p.delegate !== undefined && typeof p.delegate !== "boolean")
        throw new RpcError(ErrorCode.invalidParams, "session/new's delegate is true or false");
    if (p.mode !== undefined && !isAgentMode(p.mode))
        throw new RpcError(ErrorCode.invalidParams, "session/new's mode must be manual, auto or full");
    if (p.task !== undefined && !isTask(p.task))
        throw new RpcError(ErrorCode.invalidParams, "session/new's task needs a parent, a taskId and a scope with a document");
    return p as unknown as SessionNewParams;
}

function checkedPrompt<T extends SessionPromptParams | SessionSteerParams>(method: string, params: unknown): T {
    sessionId(method, params);
    const p = params as Record<string, unknown>;
    if (!Array.isArray(p.prompt) || p.prompt.length === 0)
        throw new RpcError(ErrorCode.invalidParams, `${method} needs a prompt`);
    if (p.model !== undefined && !isSessionModel(p.model))
        throw new RpcError(ErrorCode.invalidParams, `${method}'s model needs a providerId and a model`);
    if (p.mode !== undefined && !isAgentMode(p.mode))
        throw new RpcError(ErrorCode.invalidParams, `${method}'s mode must be manual, auto or full`);
    return p as unknown as T;
}

/** A provider's failure as its JSON-RPC error. */
async function wire<T>(work: () => T | Promise<T>): Promise<T> {
    try {
        return await work();
    } catch (error) {
        if (error instanceof InvalidParams)
            throw new RpcError(ErrorCode.invalidParams, error.message);
        if (error instanceof ProviderError)
            throw new RpcError(ErrorCode.providerFailed, error.detail || error.kind, error.data);
        throw error;
    }
}

/** How long a new session waits for the user's MCP servers before it starts without the slow ones. */
const kMcpConnectWaitMs = 5000;

function checkedServers(params: unknown): McpServerConfig[] {
    const servers = (params as Partial<McpServersSetParams> | null)?.servers;
    const valid = Array.isArray(servers) && servers.every((s: Partial<McpServerConfig>) =>
        typeof s === "object" && s !== null && typeof s.id === "string" && /^[a-z0-9-]{1,32}$/.test(s.id)
        && typeof s.name === "string" && (s.transport === "stdio" || s.transport === "http")
        && typeof s.revision === "number");
    if (!valid)
        throw new RpcError(ErrorCode.invalidParams, `${Method.mcpServersSet} needs servers with an id, a name, a transport and a revision`);
    return servers as McpServerConfig[];
}

export interface AgentOptions {
    /** Where fetched agent SDKs are unpacked. */
    vendor?: string;
    claudeSdk?: () => Promise<ClaudeAgentSdk>;
}

export class Sidecar {
    readonly api: HikariApi;
    readonly providers: ProviderService;
    tools: ToolSet;
    readonly web: WebSearch;
    catalogue: Catalogue = kCatalogue;
    readonly mcp: McpServer;
    readonly sessions: AgentSessions;
    readonly mcpClients: McpClients;
    readonly pluginTools: PluginTools;
    readonly swarms: SwarmManager;
    /** Each agent session's private tools channel, by connection. */
    private readonly channels = new Map<string, McpServer>();
    private readonly sessionModes = new Map<string, AgentModeId>();
    private readonly sessionModels = new Map<string, SessionModel>();
    private readonly swarmSessions = new Set<string>();
    private readonly claudeServers = new Map<string, McpServer>();
    private initialized = false;
    /** Some session asked for tools, so a server added now connects at once. */
    private toolsWanted = false;

    private claudeSdk?: Promise<ClaudeAgentSdk>;

    constructor(readonly peer: Peer, private readonly build: Build, providers?: ServiceOptions, agents: AgentOptions = {}) {
        this.api = new HikariApi(peer);
        const options = providers ?? { relay: new LinkRelay(peer) };
        const agentRelay = new AgentRelay(peer);
        const info = { name: "hikarisub", title: "HikariSub", version: build.buildId };
        this.providers = new ProviderService(options);
        this.web = new WebSearch(options.relay, () => this.providers.searchService);
        this.tools = new ToolSet(this.api, this.catalogue, [this.web]);
        this.mcpClients = new McpClients(connector(peer,
            (server) => agentRelay.start(mcpAgent(server), { args: [], env: {} }), options.relay, info));
        this.pluginTools = new PluginTools((method, p, signal) => peer.request(method, p, signal));
        this.swarms = new SwarmManager({
            onEvent: (event) => peer.notify(Method.swarmEvent, event),
            cancelMcpTasks: () => this.cancelAllMcpTasks(),
            runWorkerTurn: appWorkerTurns((method, params) => peer.request(method, params)),
            onQueued: (sessionId, swarmId, queued) =>
                void peer.request(Method.swarmQueued, { sessionId, swarmId, queued }).catch(() => {}),
            reportToCoordinator: (sessionId, text) =>
                void peer.request(Method.swarmReport, { sessionId, text }).catch(() => {}),
        });
        this.mcp = new McpServer((connection, client) => new HikariApi(peer, () => ({ connection, client: client() })),
            info, () => this.catalogue, () => [this.pluginTools.readOnlySource()], undefined,
            { onNotify: (connection, text) => peer.notify(Method.mcpNotify, { connection, text }), externalMcp: true });
        this.sessions = new AgentSessions((id, webSearch, params) => {
            const tasks = this.taskTools(id, params);
            const focusEmitter = new FocusHintEmitter((hint) =>
                peer.notify(Method.uiFocus, { sessionId: id, hint } satisfies UiFocusParams));
            return new ToolSet(sessionCalls(new HikariApi(peer, undefined, id), params), this.catalogue,
                () => [whileOn(this.web, webSearch), ...this.mcpClients.sources(id), this.pluginTools.source(id), ...tasks],
                { onFocusHint: (hint) => focusEmitter.emit(hint) });
        },
            (params, signal, emit) => this.providers.complete(params, signal, emit),
            (method, params) => peer.notify(method, params),
            (providerId) => this.providers.imageBudget(providerId),
            { claude: (id, params, send) => new ClaudeSession(id, params, {
                sdk: agents.claudeSdk ?? (() => this.vendoredClaudeSdk(options.relay, agents.vendor)),
                spawn: (o) => agentRelay.start("claude", { args: o.args, env: o.env, signal: o.signal }),
                mcp: this.claudeServer(id, params, info),
                skills: new Skills(new HikariApi(peer, undefined, id)),
                kindOf: (tool) => this.kindOf(tool),
                send,
            }),
            codex: (id, params, send) => new CodexSession(id, params, {
                spawn: (session) => agentRelay.start("codex", { args: [], env: {}, session }),
                kindOf: (tool) => this.kindOf(tool),
                send,
                version: build.version,
                skills: new Skills(new HikariApi(peer, undefined, id)),
            }),
            acp: (id, params, send) => new AcpSession(id, params, {
                spawn: (session) => agentRelay.start(params.agent!, { args: [], env: {}, session }),
                kindOf: (tool) => this.kindOf(tool),
                send,
                version: build.version,
                skills: new Skills(new HikariApi(peer, undefined, id)),
            }) },
            (id) => new Skills(new HikariApi(peer, undefined, id)),
            (providerId, model) => this.providers.capabilitiesFor(providerId, model),
            (id, params) => sessionCalls(new HikariApi(peer, undefined, id), params));
        peer.onRequest(Method.initialize, (params) => this.initialize(params));
        this.handle(Method.sessionNew, (params) => {
            const checked = checkedNew(params);
            this.sessionModes.set(checked.sessionId, checked.mode ?? "manual");
            this.noteSession(checked);
            const opened = this.sessions.open(checked);
            this.toolsWanted = true;
            if (this.mcpClients.size === 0)
                return opened;
            return Promise.race([this.mcpClients.ensure(), Bun.sleep(kMcpConnectWaitMs)]).then(() => opened);
        });
        this.handle(Method.mcpServersSet, (params) =>
            this.mcpClients.set(checkedServers(params)).then(() => {
                if (this.toolsWanted)
                    void this.mcpClients.ensure();
                return null;
            }));
        this.handle(Method.pluginToolsSet, (params) => {
            const tools = checkedPluginTools(params);
            if (!tools)
                throw new RpcError(ErrorCode.invalidParams,
                    `${Method.pluginToolsSet} needs tools with a name, a description, an input schema and readOnly`);
            this.pluginTools.set(tools);
            return null;
        });
        this.handle(Method.sessionPrompt, (params) =>
            wire(() => {
                const checked = checkedPrompt<SessionPromptParams>(Method.sessionPrompt, params);
                if (checked.mode !== undefined) {
                    this.sessionModes.set(checked.sessionId, checked.mode);
                    this.swarms.forSession(checked.sessionId)?.setCoordinatorMode(checked.mode);
                }
                this.noteSession(checked);
                if (!checked.automatic)
                    this.swarms.forSession(checked.sessionId)?.release();
                return this.sessions.prompt(checked);
            }));
        this.handle(Method.sessionSteer, (params) =>
            this.sessions.steer(checkedPrompt<SessionSteerParams>(Method.sessionSteer, params)));
        this.handle(Method.sessionCancel, (params) => {
            this.sessions.cancel(sessionId(Method.sessionCancel, params));
            return null;
        });
        peer.onNotification(Method.sessionCancel, (params) => {
            const id = (params as Partial<SessionIdParams> | null)?.sessionId;
            if (typeof id === "string")
                this.sessions.cancel(id);
        });
        this.handle(Method.sessionCompact, (params) => wire(() => {
            const p = params as Partial<SessionCompactParams>;
            if (p.instruction !== undefined && typeof p.instruction !== "string")
                throw new RpcError(ErrorCode.invalidParams, `${Method.sessionCompact}'s instruction is text`);
            return this.sessions.compact({ ...p, sessionId: sessionId(Method.sessionCompact, params) });
        }));
        this.handle(Method.sessionModels, (params) => wire(async (): Promise<SessionModelsResult> => {
            const id = sessionId(Method.sessionModels, params);
            try {
                return { models: await this.sessions.models(id) };
            } catch (error) {
                if (error instanceof RpcError)
                    throw error;
                throw new RpcError(ErrorCode.providerFailed, error instanceof Error ? error.message : String(error));
            }
        }));
        this.handle(Method.sessionClose, (params) => {
            const id = sessionId(Method.sessionClose, params);
            this.sessions.close(id);
            this.sessionModes.delete(id);
            this.sessionModels.delete(id);
            this.swarmSessions.delete(id);
            this.claudeServers.delete(id);
            if ((params as SessionCloseParams).discard === true)
                this.swarms.discard(id);
            return null;
        });
        this.handle(Method.providersSet, (params) => wire(() => this.providers.set(params)));
        this.handle(Method.modelsList, (params, signal) => wire(() => this.providers.models(params, signal)));
        this.handle(Method.conversationEnd, (params, signal) => wire(() => this.providers.endConversation(params, signal)));
        this.handle(Method.complete, (params, signal) => wire(() => this.providers.complete(params, signal,
            (stream, update) => peer.notify(Method.sessionUpdate, { stream, update } satisfies UpdateParams))));
        this.handle(Method.translate, (params, signal) => {
            const p = checkedTranslate(params);
            return wire(() => translate(p, signal, {
                complete: (providerId, request, s) => this.providers.complete({ stream: p.stream, providerId, request }, s,
                    () => {}),
                project: async (document) => {
                    const found = await this.api.call("translation.project", { document });
                    return found.folder === null ? undefined : found.files;
                },
                notify: (progress) => peer.notify(Method.translateProgress, progress),
            }));
        });
        this.handle(Method.searchTest, (params) => wire(() =>
            this.web.test(checked<{ service: SearchService }>(kSchemas.searchTestParams, params).service)));
        this.handle(Method.toolsList, (params) => ({ tools: this.tools.list((params as ToolsListParams | null)?.all === true) }));
        this.handle(Method.toolsCall, (params) => {
            const p = (params ?? {}) as Partial<ToolsCallParams>;
            if (typeof p.name !== "string")
                throw new RpcError(ErrorCode.invalidParams, "_hikari/tools.call needs a tool name");
            return this.tools.call(p.name, p.arguments);
        });
        this.handle(Method.mcpMessage, (params): Promise<McpMessageResult> => {
            const p = (params ?? {}) as Partial<McpMessageParams>;
            if (typeof p.connection !== "string" || typeof p.text !== "string")
                throw new RpcError(ErrorCode.invalidParams, "_hikari/mcp.message needs a connection and a text");
            return this.mcpFor(p.connection, info).message(p.connection, p.text, p.http, p.config);
        });
        peer.onNotification(Method.mcpClosed, (params) => {
            const connection = (params as Partial<McpClosedParams> | null)?.connection;
            if (typeof connection !== "string")
                return;
            (this.channels.get(connection) ?? this.mcp).closed(connection);
            this.channels.delete(connection);
        });
        this.handle(Method.swarmCommand, (params) => {
            const p = params as { swarmId?: unknown; sessionId?: unknown; command?: unknown } | null;
            if (!isObject(p) || !isObject(p.command) || typeof p.command.command !== "string")
                throw new RpcError(ErrorCode.invalidParams, `${Method.swarmCommand} needs a command object`);
            const cmd = p.command as SwarmCommand;
            const runtime = typeof p.swarmId === "string" ? this.swarms.get(p.swarmId)
                : typeof p.sessionId === "string" ? this.swarms.forSession(p.sessionId)
                : undefined;
            if (!runtime) {
                if (cmd.command === "stop_all") {
                    this.swarms.stopAll(cmd.reason);
                    return { ok: true, state: "stopped" };
                }
                throw new RpcError(ErrorCode.invalidParams, "No matching active swarm found");
            }
            try {
                return runtime.handleCommand(cmd);
            } catch (error) {
                throw new RpcError(ErrorCode.invalidParams, error instanceof Error ? error.message : String(error));
            }
        });
        this.handle(Method.swarmSnapshot, (params) => {
            const p = (params ?? {}) as { swarmId?: unknown; sessionId?: unknown };
            if (typeof p.swarmId === "string")
                return { snapshot: this.swarms.get(p.swarmId)?.snapshot() ?? null };
            if (typeof p.sessionId === "string")
                return { snapshot: this.swarms.forSession(p.sessionId)?.snapshot() ?? null };
            return { snapshots: this.swarms.listSnapshots() };
        });
    }

    private vendoredClaudeSdk(relay: Relay, vendorRoot: string | undefined): Promise<ClaudeAgentSdk> {
        if (!vendorRoot)
            return Promise.reject(new Error("Qt gave the sidecar no vendor folder"));
        return this.claudeSdk ??= loadClaudeAgentSdk(relayFetch(relay, { kind: "npm" }), vendorRoot).catch((error: unknown) => {
            this.claudeSdk = undefined;
            throw error;
        });
    }

    cancelAllMcpTasks(): number {
        let cancelled = this.mcp.cancelAllTasks();
        for (const channel of this.channels.values())
            cancelled += channel.cancelAllTasks();
        return cancelled;
    }

    private noteSession({ sessionId, model, workflowMode }: SessionNewParams | SessionPromptParams): void {
        if (model) {
            this.sessionModels.set(sessionId, model);
            this.swarms.forSession(sessionId)?.setCoordinatorModel(model);
        }
        const isSwarm = workflowMode === undefined ? this.swarmSessions.has(sessionId) : workflowMode === "swarm";
        if (isSwarm === this.swarmSessions.has(sessionId))
            return;
        if (isSwarm)
            this.swarmSessions.add(sessionId);
        else
            this.swarmSessions.delete(sessionId);
        this.claudeServers.get(sessionId)?.toolsChanged();
        this.channels.get(kChannelPrefix + sessionId)?.toolsChanged();
    }

    private swarmForSession(sessionId: string, params: SessionNewParams | undefined, use: SwarmUse): SwarmRuntime {
        const known = this.swarms.forSession(sessionId);
        const isOver = known?.runState === "stopped" || known?.runState === "done";
        if (known && (!isOver || use === "read" || known.reopen()))
            return known;
        if (use !== "create")
            throw new Error(known ? "This swarm has ended. Start a new one with swarm_add." : "No swarm yet. Add workers with swarm_add first.");
        const model = this.sessionModels.get(sessionId) ?? params?.model ?? { providerId: "", model: "" };
        const coordinatorMode = this.sessionModes.get(sessionId) ?? params?.mode ?? "manual";
        return this.swarms.getOrCreate({
            sessionId,
            coordinatorModel: model,
            coordinatorMode,
            coordinatorHistory: () => {
                const session = this.sessions.get(sessionId);
                return session && "history" in session && Array.isArray(session.history) ? session.history : [];
            },
        });
    }

    private claudeServer(id: string, params: SessionNewParams, info: ServerInfo): McpServer {
        const server = new McpServer(() => sessionCalls(new HikariApi(this.peer, undefined, id), params), info,
            () => this.catalogue, () => [...this.taskTools(id, params), this.pluginTools.source(id)]);
        this.claudeServers.set(id, server);
        return server;
    }

    /** A `channel:<session>` connection is that session's agent, and its calls are the session's. */
    private mcpFor(connection: string, info: ServerInfo): McpServer {
        if (!connection.startsWith(kChannelPrefix))
            return this.mcp;
        const session = connection.slice(kChannelPrefix.length);
        if (!this.sessions.has(session))
            throw new RpcError(ErrorCode.invalidParams, `No session is named "${session}"`);
        let channel = this.channels.get(connection);
        if (!channel) {
            const params = this.sessions.params(session);
            const tasks = this.taskTools(session, params);
            channel = new McpServer(() => whileTurnRuns(sessionCalls(new HikariApi(this.peer, undefined, session), params),
                () => this.sessions.get(session)), info, () => this.catalogue, () => [...tasks, this.pluginTools.source(session)],
                undefined, { onNotify: (conn, text) => this.peer.notify(Method.mcpNotify, { connection: conn, text }) });
            this.channels.set(connection, channel);
        }
        return channel;
    }

    private taskTools(sessionId: string, params: SessionNewParams | undefined): ToolSource[] {
        const membership = params?.task?.swarm;
        if (membership) {
            return [new SwarmTools(() => {
                const swarm = this.swarms.get(membership.swarmId);
                if (!swarm)
                    throw new Error("This swarm has ended.");
                return swarm;
            }, membership.worker, () => true)];
        }
        if (!params?.delegate)
            return [];
        return [
            new TaskTools(sessionId, (method, p) => this.peer.request(method, p)),
            new SwarmTools((use) => this.swarmForSession(sessionId, params, use), "coordinator",
                () => this.swarmSessions.has(sessionId)),
        ];
    }

    private kindOf(tool: string): ToolCallKind {
        if (tool === "document_apply" || tool === "document_script" || tool === "hss_patch")
            return "edit";
        if (tool === kReadSkillTool.name)
            return "read";
        if (this.pluginTools.readOnly(tool))
            return "read";
        return this.tools.list(true).find((t) => t.name === tool)?.annotations.readOnlyHint ? "read" : "other";
    }

    /** Registers a Qt request that only runs after `initialize`. */
    handle(method: string, handler: (params: unknown, signal: AbortSignal) => unknown): void {
        this.peer.onRequest(method, (params, signal) => {
            if (!this.initialized)
                throw new RpcError(ErrorCode.notInitialized, "initialize first");
            return handler(params, signal);
        });
    }

    private initialize(params: unknown): InitializeResult {
        const p = (params ?? {}) as Partial<InitializeParams>;
        if (typeof p.protocolVersion !== "number")
            throw new RpcError(ErrorCode.invalidParams, "initialize needs protocolVersion");
        if (p.hikariApi !== undefined) {
            if (!isReference(p.hikariApi))
                throw new RpcError(ErrorCode.invalidParams, "initialize's hikariApi isn't an HA1 reference");
            this.catalogue = new Catalogue(p.hikariApi);
            this.tools = new ToolSet(this.api, this.catalogue, [this.web]);
        }
        this.initialized = true;
        return {
            protocolVersion: kProtocolVersion,
            hikariApiVersion: this.build.hikariApiVersion,
            requiredApiVersion: kRequiredApiVersion,
            version: this.build.version,
            buildId: this.build.buildId,
            versions: { bun: Bun.version, ...this.build.packages },
            capabilities: {},
        };
    }
}
