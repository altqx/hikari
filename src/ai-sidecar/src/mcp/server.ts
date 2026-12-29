import { RpcError } from "../rpc";
import { kReadSkillTool, parseSkillUri, Skills } from "../skills/skills";
import { kCatalogue, type Catalogue, type Tool } from "../tools/catalogue";
import type { JsonSchema } from "../tools/schema";
import { ToolSet, type CallToolResult, type HikariCalls, type ToolCallContext, type ToolSource } from "../tools/toolset";
import { httpStatus, McpError } from "./errors";
import { Prompts } from "./prompts";
import { Resources, type ClipResolver } from "./resources";
import { kRelatedTaskMeta, TaskManager, type TaskRuntimeOptions } from "./tasks";

export const kProtocolVersion = "2026-07-28";
/** The versions before 2026-07-28, which open with `initialize`; the newest first. */
export const kLegacyVersions = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"] as const;

export const kMeta = {
    protocolVersion: "io.modelcontextprotocol/protocolVersion",
    clientCapabilities: "io.modelcontextprotocol/clientCapabilities",
    clientInfo: "io.modelcontextprotocol/clientInfo",
    serverInfo: "io.modelcontextprotocol/serverInfo",
} as const;

export const kProfiles = ["progressive", "code-mode", "full"] as const;
export type McpProfile = typeof kProfiles[number];
export const kMaxGroups = 32;

export interface McpConfig {
    profile?: McpProfile | string;
    groups?: string[];
}

export const kCodeModeTools: ReadonlySet<string> = new Set([
    "search_tools",
    "documents_list",
    "documents_get",
    "lines_find",
    "blocks_list",
    "document_script",
    "document_apply",
    "hss_patch",
    "hss_check",
    "video_info",
    "audio_info",
    "files_read",
]);

const kInstructions = "Tools, resources, prompts, skills, and async tasks for the subtitle Documents open in HikariSub. "
    + "Core tools (documents_list, lines_find, lines_list, styles_list, info_list, document_apply, document_script) "
    + "are offered up front; "
    + "call search_tools to discover and activate specialized groups (typeset, visual, fonts, qc, translate, karaoke, timing, automation, hss, "
    + "effects, plugins, git, media, workspace, app), which emits notifications/tools/list_changed. "
    + "Prefer document_script for bulk programmatic edits (>5 lines) with dry_run preview, search_tools({ group: \"hss\" }) "
    + "(or the code-mode profile) for hss_patch/hss_check structured .hss edits, and project_open_document (workspace group) "
    + "to open project tabs; over external MCP, only document_apply, document_script, hss_patch (landing in HikariSub's review queue "
    + "against the current revision), and project_open_document mutate state. "
    + "Read live hikari:// resources (hikari://document/hss, hikari://nodes/catalogue, hikari://media/active, "
    + "hikari://fonts/active, hikari://app/commands, hikari://app/panels, hikari://documents/<id>/*, hikari://clips/<id>) "
    + "and authoritative hikari://spec/* reference docs; discover domain playbooks via SEP-2640 skills/list, skills/get, "
    + "and skill://<name>/<path> (or read_skill fallback; skills grant no permission); use prompts/list for guided "
    + "workflows and pass task:{} on "
    + "tools/call for async io.modelcontextprotocol/tasks execution.";

/** The Streamable HTTP headers that must agree with the message. */
export interface HttpHeaders {
    protocolVersion?: string;
    method?: string;
    name?: string;
}

/** The answer to one client message: the JSON-RPC reply, if any, its Streamable HTTP status, and sync notifications. */
export interface Answer {
    reply?: string;
    status: number;
    notifications?: string[];
}

export interface ServerInfo {
    name: string;
    title: string;
    version: string;
}

export interface McpServerOptions {
    defaultConfig?: McpConfig;
    prompts?: Prompts;
    tasks?: TaskRuntimeOptions;
    clips?: ClipResolver;
    onNotify?: (connection: string, message: string) => void;
    externalMcp?: boolean;
}

/** The calls one connection's tools make into HA1, which Qt runs as that connection's caller. */
export type CallsFor = (connection: string, client: () => string | undefined) => HikariCalls;
export type SkillsFor = (calls: HikariCalls) => Skills;

type Id = string | number;

class Failure extends RpcError {
    constructor(code: number, message: string, data?: unknown, readonly status = httpStatus(code)) {
        super(code, message, data);
    }
}

interface EffectiveConfig {
    profile: McpProfile;
    profileOverride: boolean;
    extraGroups: ReadonlySet<string>;
}

interface Connection {
    readonly name: string;
    calls: HikariCalls;
    tools: ToolSet;
    /** Looked up again on each tools/list, so read_skill reads what the list offered. */
    skills?: Skills;
    resources: Resources;
    tasks: TaskManager;
    client?: string;
    profile: McpProfile;
    extraGroups: Set<string>;
    activated: Set<string>;
    running: Map<Id, AbortController>;
    cancelled: Set<Id>;
}

function isObject(value: unknown): value is Record<string, unknown> {
    return typeof value === "object" && value !== null && !Array.isArray(value);
}

function isId(value: unknown): value is Id {
    return typeof value === "string" || (typeof value === "number" && Number.isInteger(value));
}

function isProgressToken(value: unknown): value is string | number {
    return typeof value === "string" || (typeof value === "number" && Number.isFinite(value));
}

function clientName(info: unknown): string | undefined {
    if (!isObject(info))
        return undefined;
    const name = typeof info.title === "string" && info.title ? info.title : info.name;
    return typeof name === "string" && name ? name.slice(0, 80) : undefined;
}

/** `Mcp-Name`'s value: plain, or `=?base64?…?=` for what HTTP headers can't carry. */
function decodedHeader(value: string): string {
    const encoded = /^=\?base64\?(.*)\?=$/.exec(value);
    return encoded ? Buffer.from(encoded[1]!, "base64").toString("utf8") : value;
}

function reply(id: Id | null, body: { result: unknown } | { error: unknown }, status = 200,
    notifications?: string[]): Answer {
    return {
        reply: JSON.stringify({ jsonrpc: "2.0", id, ...body }),
        status,
        ...(notifications && notifications.length > 0 ? { notifications } : {}),
    };
}

function failed(id: Id | null, error: Failure, notifications?: string[]): Answer {
    const body = error.data === undefined ? { code: error.code, message: error.message }
        : { code: error.code, message: error.message, data: error.data };
    return reply(id, { error: body }, error.status, notifications);
}

function parseProfile(value: unknown): McpProfile {
    if (value === undefined)
        return "progressive";
    if (typeof value === "string" && (kProfiles as readonly string[]).includes(value))
        return value as McpProfile;
    throw new Failure(McpError.invalidParams, `Unknown MCP profile: ${String(value)}. Expected one of ${kProfiles.join(", ")}.`,
        undefined, 400);
}

function parseGroups(value: unknown): string[] {
    if (value === undefined)
        return [];
    if (!Array.isArray(value) || !value.every((g) => typeof g === "string"))
        throw new Failure(McpError.invalidParams, "MCP groups must be an array of group names.", undefined, 400);
    const deduped: string[] = [];
    const seen = new Set<string>();
    for (const raw of value) {
        const name = raw.trim();
        if (!name || seen.has(name))
            continue;
        seen.add(name);
        if (deduped.length >= kMaxGroups)
            throw new Failure(McpError.invalidParams, `Too many MCP tool groups (limit ${kMaxGroups}).`, undefined, 400);
        deduped.push(name);
    }
    return deduped;
}

function envConfig(): McpConfig {
    const profile = process.env.HIKARI_MCP_PROFILE?.trim();
    const groupsRaw = process.env.HIKARI_MCP_GROUPS?.trim();
    const groups = groupsRaw ? [...new Set(groupsRaw.split(",").map((g) => g.trim()).filter(Boolean))].slice(0, kMaxGroups) : undefined;
    return {
        ...(profile ? { profile } : {}),
        ...(groups && groups.length > 0 ? { groups } : {}),
    };
}

function compactInputSchema(schema: JsonSchema, depth = 0): JsonSchema {
    const out: JsonSchema = {};
    for (const [key, value] of Object.entries(schema)) {
        if (key === "additionalProperties" && value === false)
            continue;
        if (key === "description" && depth >= 2)
            continue;
        if (depth >= 1 && (key === "minLength" || key === "maxLength" || key === "minItems" || key === "maxItems"
            || key === "minimum" || key === "maximum"))
            continue;
        if (key === "properties" && isObject(value)) {
            out.properties = Object.fromEntries(Object.entries(value)
                .map(([propName, prop]) => [propName, isObject(prop) ? compactInputSchema(prop, depth + 1) : prop]));
        } else if (key === "items" && isObject(value)) {
            out.items = compactInputSchema(value, depth + 1);
        } else if ((key === "oneOf" || key === "anyOf") && Array.isArray(value)) {
            out[key] = value.map((branch) => (isObject(branch) ? compactInputSchema(branch, depth + 1) : branch));
        } else {
            out[key] = value;
        }
    }
    return out;
}

function projectMcpTool(t: Tool): Tool {
    const description = t.name === "search_tools"
        ? "Finds and activates more tools by query or group."
        : t.description;
    return {
        ...t,
        description,
        inputSchema: compactInputSchema(t.inputSchema),
    };
}

function capabilities(): Record<string, unknown> {
    return {
        tools: { listChanged: true },
        resources: {},
        prompts: { listChanged: false },
        tasks: {
            list: {},
            cancel: {},
            requests: {
                tools: { call: {} },
            },
        },
        extensions: {
            "io.modelcontextprotocol/tasks": {},
            "io.modelcontextprotocol/skills": { directoryRead: true },
        },
        experimental: {
            "io.modelcontextprotocol/skills": { directoryRead: true },
        },
    };
}

/**
 * HikariSub's MCP server for agents outside it: MCP 2026-07-28, where every request carries its version in
 * `_meta`, and the versions before it, which open with `initialize`. It answers one message at a time for any
 * transport; Rust owns the listeners and checks who connects.
 */
export class McpServer {
    private readonly connections = new Map<string, Connection>();
    private readonly listeners = new Map<string, Set<(message: string) => void>>();
    private readonly prompts: Prompts;
    private readonly defaultConfig?: McpConfig;
    private readonly taskOptions?: TaskRuntimeOptions;
    private readonly clipResolver?: ClipResolver;
    private readonly onNotify?: (connection: string, message: string) => void;
    private readonly externalMcp: boolean;

    constructor(private readonly callsFor: CallsFor, private readonly info: ServerInfo,
        private readonly catalogue: () => Catalogue = () => kCatalogue,
        private readonly sources: () => readonly ToolSource[] = () => [],
        private readonly skillsFor: SkillsFor = (calls) => new Skills(calls),
        options: McpServerOptions = {}) {
        this.prompts = options.prompts ?? new Prompts();
        this.defaultConfig = options.defaultConfig;
        this.taskOptions = options.tasks;
        this.clipResolver = options.clips;
        this.onNotify = options.onNotify;
        this.externalMcp = options.externalMcp === true;
    }

    /** Subscribes to every notification emitted for `connection` (sync and async); returns an unsubscribe handle. */
    subscribe(connection: string, listener: (message: string) => void): () => void {
        let set = this.listeners.get(connection);
        if (!set) {
            set = new Set();
            this.listeners.set(connection, set);
        }
        set.add(listener);
        return () => {
            const existing = this.listeners.get(connection);
            if (!existing)
                return;
            existing.delete(listener);
            if (existing.size === 0)
                this.listeners.delete(connection);
        };
    }

    async message(connection: string, text: string, http?: HttpHeaders, config?: McpConfig): Promise<Answer> {
        let message: unknown;
        try {
            message = JSON.parse(text);
        } catch {
            return failed(null, new Failure(McpError.parse, "Parse error"));
        }
        if (Array.isArray(message))
            return failed(null, new Failure(McpError.invalidRequest, "Batches aren't supported"));
        if (!isObject(message) || message.jsonrpc !== "2.0")
            return failed(null, new Failure(McpError.invalidRequest, "Not a JSON-RPC 2.0 message"));
        const id = message.id;
        if (typeof message.method !== "string") {
            if (isId(id) && ("result" in message || "error" in message))
                return { status: 202 };
            return failed(isId(id) ? id : null, new Failure(McpError.invalidRequest, "A request needs a method"));
        }
        const state = this.connection(connection);
        if (id === undefined) {
            this.notified(state, message.method, message.params, http !== undefined);
            return { status: 202 };
        }
        if (!isId(id))
            return failed(null, new Failure(McpError.invalidRequest, "A request's id is a string or an integer"));

        const controller = new AbortController();
        state.running.set(id, controller);
        const collected: string[] = [];
        try {
            const effective = this.resolveRequestConfig(state, config);
            const answer = await this.request(state, id, message.method, message.params, http, effective, controller.signal, collected);
            if (state.cancelled.has(id))
                return { status: 202 };
            return collected.length > 0 ? { ...answer, notifications: collected } : answer;
        } catch (error) {
            if (state.cancelled.has(id))
                return { status: 202 };
            if (error instanceof Failure)
                return failed(id, error, collected);
            if (error instanceof RpcError) {
                const status = httpStatus(error.code);
                return failed(id, new Failure(error.code, error.message, error.data, status), collected);
            }
            return failed(id, new Failure(McpError.internalError, error instanceof Error ? error.message : String(error)), collected);
        } finally {
            if (state.running.get(id) === controller)
                state.running.delete(id);
            state.cancelled.delete(id);
        }
    }

    /** Tells every client to list the tools again. */
    toolsChanged(): void {
        for (const state of this.connections.values())
            this.emit(state, { jsonrpc: "2.0", method: "notifications/tools/list_changed" });
    }

    /** Forgets a connection that closed and cancels its running session tasks. */
    closed(connection: string): void {
        const state = this.connections.get(connection);
        this.listeners.delete(connection);
        if (!state)
            return;
        state.tasks.dispose();
        for (const controller of state.running.values())
            controller.abort(new Error("Connection closed"));
        this.connections.delete(connection);
    }

    /** Cancels every active async MCP task and in-flight request across all connections. */
    cancelAllTasks(): number {
        let cancelled = 0;
        for (const state of this.connections.values()) {
            for (const task of state.tasks.list().tasks) {
                if (task.status === "working" || task.status === "input_required") {
                    try {
                        state.tasks.cancel(task.taskId);
                        cancelled++;
                    } catch {
                    }
                }
            }
            for (const controller of state.running.values())
                controller.abort(new Error("Emergency stop"));
        }
        return cancelled;
    }

    private connection(name: string): Connection {
        let state = this.connections.get(name);
        if (!state) {
            const calls = this.callsFor(name, () => state!.client);
            const tools = new ToolSet(calls, this.catalogue(), this.sources,
                this.externalMcp ? { externalMcp: true } : undefined);
            const defaults = this.defaultConfig ?? envConfig();
            let profile: McpProfile = "progressive";
            try {
                profile = parseProfile(defaults.profile);
            } catch {
                profile = "progressive";
            }
            const extraGroups = new Set<string>();
            if (Array.isArray(defaults.groups)) {
                const valid = new Set(tools.availableGroups());
                for (const group of defaults.groups)
                    if (valid.has(group))
                        extraGroups.add(group);
            }
            const created: Connection = {
                name,
                calls,
                tools,
                resources: new Resources(calls, this.clipResolver),
                tasks: new TaskManager((payload) => this.emit(created, payload), this.taskOptions),
                profile,
                extraGroups,
                activated: new Set(),
                running: new Map(),
                cancelled: new Set(),
            };
            state = created;
            this.connections.set(name, state);
        }
        return state;
    }

    private emit(state: Connection, payload: Record<string, unknown>, collector?: string[]): void {
        const encoded = JSON.stringify(payload);
        collector?.push(encoded);
        this.onNotify?.(state.name, encoded);
        const subs = this.listeners.get(state.name);
        if (subs)
            for (const listener of subs)
                listener(encoded);
    }

    private resolveRequestConfig(state: Connection, config: McpConfig | undefined): EffectiveConfig {
        if (!config || (config.profile === undefined && config.groups === undefined))
            return { profile: state.profile, profileOverride: false, extraGroups: state.extraGroups };
        const profileOverride = config.profile !== undefined;
        const profile = profileOverride ? parseProfile(config.profile) : state.profile;
        const extraGroups = new Set(state.extraGroups);
        if (config.groups !== undefined) {
            const groups = parseGroups(config.groups);
            const valid = new Set(state.tools.availableGroups());
            for (const group of groups) {
                if (!valid.has(group))
                    throw new Failure(McpError.invalidParams,
                        `Unknown MCP tool group: ${group}. Valid groups: ${[...valid].join(", ")}.`, undefined, 400);
                extraGroups.add(group);
            }
        }
        return { profile, profileOverride, extraGroups };
    }

    private applySessionConfig(state: Connection, raw: unknown): void {
        if (!isObject(raw))
            return;
        if (raw.profile !== undefined) {
            try {
                state.profile = parseProfile(raw.profile);
            } catch (error) {
                console.error(`mcp configure ignored invalid profile: ${error instanceof Error ? error.message : String(error)}`);
            }
        }
        if (raw.groups !== undefined) {
            try {
                const groups = parseGroups(raw.groups);
                const valid = new Set(state.tools.availableGroups());
                for (const group of groups) {
                    if (valid.has(group))
                        state.extraGroups.add(group);
                    else
                        console.error(`mcp configure ignored unknown group: ${group}`);
                }
            } catch (error) {
                console.error(`mcp configure ignored invalid groups: ${error instanceof Error ? error.message : String(error)}`);
            }
        }
    }

    private notified(state: Connection, method: string, params: unknown, isHttp: boolean): void {
        if (method === "_hikari/mcp.configure") {
            if (!isHttp)
                this.applySessionConfig(state, params);
            return;
        }
        if (method !== "notifications/cancelled" || !isObject(params))
            return;
        const id = params.requestId;
        if (isId(id)) {
            const controller = state.running.get(id);
            if (controller) {
                state.cancelled.add(id);
                controller.abort(new Error("Request cancelled"));
            }
        }
    }

    private async request(state: Connection, id: Id, method: string, params: unknown,
                          http: HttpHeaders | undefined,
                          effective: EffectiveConfig,
                          signal: AbortSignal,
                          collector: string[]): Promise<Answer> {
        if (params !== undefined && !isObject(params))
            throw new Failure(McpError.invalidParams, "params must be an object");
        const meta = params?._meta;
        const version = isObject(meta) ? meta[kMeta.protocolVersion] : undefined;
        if (version === undefined)
            return reply(id, { result: await this.legacy(state, method, params, http, effective, signal, collector) });
        if (typeof version !== "string" || version !== kProtocolVersion)
            throw new Failure(McpError.unsupportedProtocolVersion, "Unsupported protocol version",
                { supported: [kProtocolVersion], requested: version });
        const clientCapabilities = (meta as Record<string, unknown>)[kMeta.clientCapabilities];
        if (!isObject(clientCapabilities))
            throw new Failure(McpError.invalidParams, `_meta needs ${kMeta.clientCapabilities}`, undefined, 400);
        if (http)
            this.checkHeaders(http, version, method, params!);
        state.client = clientName((meta as Record<string, unknown>)[kMeta.clientInfo]) ?? state.client;
        const result = method === "server/discover" ? this.discover() : await this.dispatch(state, method, params, effective, signal, collector);
        const existingMeta = isObject(result._meta) ? result._meta : {};
        return reply(id, { result: { ...result, resultType: "complete", _meta: { ...existingMeta, [kMeta.serverInfo]: this.info } } });
    }

    private checkHeaders(http: HttpHeaders, version: string, method: string, params: Record<string, unknown>): void {
        if (http.protocolVersion !== version)
            throw new Failure(McpError.headerMismatch, "MCP-Protocol-Version differs from the request's _meta");
        if (http.method !== method)
            throw new Failure(McpError.headerMismatch, "Mcp-Method differs from the request's method");
        const named = method === "resources/read" ? params.uri
            : method === "tools/call" || method === "prompts/get" || method === "skills/get" ? params.name : undefined;
        if (named !== undefined && (http.name === undefined || decodedHeader(http.name) !== named))
            throw new Failure(McpError.headerMismatch, "Mcp-Name differs from the request's params");
    }

    private async legacy(state: Connection, method: string, params: Record<string, unknown> | undefined,
                         http: HttpHeaders | undefined,
                         effective: EffectiveConfig,
                         signal: AbortSignal,
                         collector: string[]): Promise<Record<string, unknown>> {
        if (method === "server/discover" || http?.protocolVersion === kProtocolVersion)
            throw new Failure(McpError.invalidParams, `_meta needs ${kMeta.protocolVersion}`, undefined, 400);
        if (method !== "initialize")
            return this.dispatch(state, method, params, effective, signal, collector);
        const requested = params?.protocolVersion;
        state.client = clientName(params?.clientInfo) ?? state.client;
        return {
            protocolVersion: kLegacyVersions.find((v) => v === requested) ?? kLegacyVersions[0],
            capabilities: capabilities(),
            serverInfo: this.info,
            instructions: kInstructions,
        };
    }

    private discover(): Record<string, unknown> {
        return {
            supportedVersions: [kProtocolVersion],
            capabilities: capabilities(),
            instructions: kInstructions,
        };
    }

    private advertisedTools(state: Connection, effective: EffectiveConfig): Tool[] {
        const all = state.tools.list(true);
        if (effective.profile === "full")
            return all.map(projectMcpTool);
        const alwaysOfferedSources = new Set(
            this.sources().filter((s) => s.offered).flatMap((s) => s.tools().map((t) => t.name)));
        const includeActivated = !effective.profileOverride || effective.profile === state.profile;
        const allowed = (tool: Tool): boolean => {
            if (alwaysOfferedSources.has(tool.name) || (includeActivated && state.activated.has(tool.name)))
                return true;
            const group = tool._meta["hikari/group"];
            if (effective.extraGroups.has(group))
                return true;
            if (effective.profile === "code-mode")
                return kCodeModeTools.has(tool.name);
            return group === "core";
        };
        return all.filter(allowed).map(projectMcpTool);
    }

    private async dispatch(state: Connection, method: string,
                           params: Record<string, unknown> | undefined,
                           effective: EffectiveConfig,
                           signal: AbortSignal,
                           collector: string[]): Promise<Record<string, unknown>> {
        switch (method) {
        case "ping":
            return {};
        case "tools/list": {
            this.firstPage(params);
            state.skills = this.skillsFor(state.calls);
            const skill = await state.skills.tool();
            const tools = this.advertisedTools(state, effective);
            return { tools: [...tools, ...(skill ? [projectMcpTool(skill)] : [])] };
        }
        case "tools/call": {
            const name = params?.name;
            if (typeof name !== "string")
                throw new Failure(McpError.invalidParams, `Unknown tool: ${String(name)}`);
            if (name !== kReadSkillTool.name && !state.tools.has(name))
                throw new Failure(McpError.invalidParams, `Unknown tool: ${name}`);
            const meta = isObject(params?._meta) ? params._meta : undefined;
            const progressToken = isProgressToken(meta?.progressToken) ? meta.progressToken : undefined;
            const taskParam = params?.task;
            if (taskParam !== undefined) {
                if (!isObject(taskParam))
                    throw new Failure(McpError.invalidParams, "tools/call task parameter must be an object");
                if (name === kReadSkillTool.name) {
                    state.skills ??= this.skillsFor(state.calls);
                    if (!await state.skills.tool())
                        throw new Failure(McpError.invalidParams, `Unknown tool: ${kReadSkillTool.name}`);
                }
                const created = state.tasks.create(
                    (ctx) => this.runTool(state, name, params?.arguments, effective, {
                        signal: ctx.signal,
                        reportProgress: ctx.reportProgress,
                        taskId: ctx.taskId,
                    }),
                    { ttl: taskParam.ttl as number | undefined, progressToken },
                );
                return { ...created };
            }
            const context: ToolCallContext = {
                signal,
                reportProgress: (progress, total, message) => {
                    if (progressToken === undefined)
                        return;
                    this.emit(state, {
                        jsonrpc: "2.0",
                        method: "notifications/progress",
                        params: {
                            progressToken,
                            progress,
                            ...(total !== undefined ? { total } : {}),
                            ...(message !== undefined ? { message } : {}),
                        },
                    }, collector);
                },
            };
            return { ...await this.runTool(state, name, params?.arguments, effective, context, collector) };
        }
        case "resources/list":
            this.firstPage(params);
            return { ...await state.resources.list() };
        case "resources/templates/list":
            this.firstPage(params);
            return { ...state.resources.templates() };
        case "resources/read": {
            const uri = params?.uri;
            if (typeof uri !== "string")
                throw new Failure(McpError.invalidParams, "resources/read needs a uri");
            return { ...await this.read(state, uri, signal) };
        }
        case "skills/list": {
            this.firstPage(params);
            state.skills = this.skillsFor(state.calls);
            return { skills: await state.skills.listManifestSummaries() };
        }
        case "skills/get": {
            const name = params?.name;
            if (typeof name !== "string" || name.length === 0)
                throw new Failure(McpError.invalidParams, "skills/get needs a skill name", undefined, 400);
            state.skills ??= this.skillsFor(state.calls);
            const manifest = await state.skills.getManifest(name, signal);
            if (!manifest)
                throw new Failure(McpError.invalidParams, `Unknown skill: ${name}`, { name }, 404);
            return { ...manifest };
        }
        case "prompts/list":
            this.firstPage(params);
            return { ...this.prompts.list() };
        case "prompts/get": {
            const name = params?.name;
            if (typeof name !== "string" || name.length === 0)
                throw new Failure(McpError.invalidParams, "prompts/get needs a prompt name");
            return { ...this.prompts.get(name, params?.arguments) };
        }
        case "tasks/get": {
            const taskId = this.requireTaskId(params, "tasks/get");
            return { ...state.tasks.get(taskId) };
        }
        case "tasks/result": {
            const taskId = this.requireTaskId(params, "tasks/result");
            return await state.tasks.result(taskId, signal);
        }
        case "tasks/list":
            this.firstPage(params);
            return { ...state.tasks.list() };
        case "tasks/cancel": {
            const taskId = this.requireTaskId(params, "tasks/cancel");
            return { ...state.tasks.cancel(taskId) };
        }
        default:
            throw new Failure(McpError.methodNotFound, `Method not found: ${method}`);
        }
    }

    private requireTaskId(params: Record<string, unknown> | undefined, method: string): string {
        const taskId = params?.taskId;
        if (typeof taskId !== "string" || taskId.length === 0)
            throw new Failure(McpError.invalidParams, `${method} needs a taskId`);
        return taskId;
    }

    private async runTool(state: Connection, name: string, args: unknown,
                          effective: EffectiveConfig,
                          context: ToolCallContext,
                          collector?: string[]): Promise<CallToolResult> {
        if (name === kReadSkillTool.name)
            return this.readSkill(state, args, context.signal);
        const beforeNames = name === "search_tools"
            ? new Set(this.advertisedTools(state, effective).map((t) => t.name))
            : undefined;
        const result = await state.tools.call(name, args, context);
        if (name === "search_tools" && !result.isError && isObject(result.structuredContent)
            && Array.isArray(result.structuredContent.tools)) {
            let changed = false;
            for (const item of result.structuredContent.tools) {
                if (isObject(item) && typeof item.name === "string") {
                    state.activated.add(item.name);
                    if (beforeNames && !beforeNames.has(item.name))
                        changed = true;
                }
            }
            if (changed)
                this.emit(state, { jsonrpc: "2.0", method: "notifications/tools/list_changed" }, collector);
        }
        return result;
    }

    private async readSkill(state: Connection, args: unknown, signal?: AbortSignal): Promise<CallToolResult> {
        state.skills ??= this.skillsFor(state.calls);
        if (!await state.skills.tool())
            throw new Failure(McpError.invalidParams, `Unknown tool: ${kReadSkillTool.name}`);
        return state.skills.read(isObject(args) ? args : {}, signal);
    }

    private async read(state: Connection, uri: string, signal?: AbortSignal) {
        const parsedSkill = parseSkillUri(uri);
        if (parsedSkill === "invalid")
            throw new Failure(McpError.invalidParams, "Invalid skill URI", { uri }, 400);
        if (parsedSkill !== undefined) {
            state.skills ??= this.skillsFor(state.calls);
            const file = await state.skills.readFileRaw(parsedSkill.name, parsedSkill.path, signal);
            if (!file)
                throw new Failure(McpError.invalidParams, "Resource not found", { uri }, 404);
            return {
                contents: [{
                    uri: file.uri,
                    mimeType: file.mimeType,
                    text: file.text,
                    _meta: {
                        "hikari/origin": file.origin,
                        "hikari/grantsPermission": false,
                        "hikari/sha256": file.sha256,
                    },
                }],
            };
        }
        try {
            return await state.resources.read(uri);
        } catch (error) {
            if (error instanceof RpcError && error.code === McpError.invalidParams) {
                const status = error.message === "Resource not found" ? 404 : httpStatus(error.code);
                throw new Failure(error.code, error.message, error.data, status);
            }
            throw error;
        }
    }

    /** Every list fits one page, so no cursor is ever handed out. */
    private firstPage(params: Record<string, unknown> | undefined): void {
        if (params?.cursor !== undefined)
            throw new Failure(McpError.invalidParams, "Unknown cursor");
    }
}

export { kRelatedTaskMeta };
