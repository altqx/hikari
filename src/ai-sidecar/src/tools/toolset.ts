import { ErrorCode, type UiFocusHint } from "../protocol";
import type { SearchService } from "../providers/types";
import { RpcError } from "../rpc";
import type { CommandsListResult, OperationName, Operations, VideoFrameResult } from "./api.gen";
import { kCatalogue, type Catalogue, type Entry, type Tool } from "./catalogue";
import { runDocumentScript } from "./code_mode";
import { focusHintFromToolCall } from "./focus";
import { kDefaultImageBudget, type ImageBudget } from "./images";
import { pngFromBgra } from "./png";

export type TextContent = { type: "text"; text: string };
export type ImageContent = { type: "image"; data: string; mimeType: string };
export type AudioContent = { type: "audio"; data: string; mimeType: string };
export type ResourceLinkContent = {
    type: "resource_link";
    uri: string;
    name: string;
    title?: string;
    description?: string;
    mimeType?: string;
    size?: number;
};
export type Content = TextContent | ImageContent | AudioContent | ResourceLinkContent;

export function audioContent(data: string, mimeType: string): AudioContent {
    return { type: "audio", data, mimeType };
}

export function resourceLinkContent(link: Omit<ResourceLinkContent, "type">): ResourceLinkContent {
    return { type: "resource_link", ...link };
}

/** The user's search service couldn't search: its plan has none left, or it refused the key. */
export interface SearchFailure {
    service: SearchService;
    reason: "usedUp" | "key";
    httpStatus: number;
}

/** MCP's CallToolResult, plus why the search service failed. */
export interface CallToolResult {
    content: Content[];
    structuredContent?: Record<string, unknown>;
    isError?: boolean;
    searchFailure?: SearchFailure;
}

export interface ToolCallContext {
    signal: AbortSignal;
    reportProgress(progress: number, total?: number, message?: string): void;
    taskId?: string;
}

/**
 * Tools from outside HA1 that search_tools finds as one more group, such as the web search service. A source with no
 * tools now is left out of search_tools. An offered source isn't listed in search_tools' description, and its tools come
 * back by name under `alreadyOffered`, so they stay in the cached prefix.
 */
export interface ToolSource {
    readonly group: string;
    /** Its tools are offered from the start, not only once search_tools finds them. */
    readonly offered?: boolean;
    readonly description: string;
    tools(): Tool[];
    call(name: string, args: Record<string, unknown>, context?: ToolCallContext): Promise<CallToolResult>;
}

export interface HikariCalls {
    call<O extends OperationName>(operation: O, params?: Operations[O]["params"], signal?: AbortSignal): Promise<Operations[O]["result"]>;
}

const kHints: Record<string, string> = {
    invalid_params: "Check the tool's parameters and call it again.",
    not_found: "Look the id up again, with documents_list, lines_find or lines_list.",
    stale_revision: "Read the Lines again and prepare the edits against the current revision, which documents_get gives.",
    busy: "Call it again once that write is done.",
    read_only: "Wait for the macro to finish, or work on another Document.",
    protected: "Work on another Document.",
    unknown_operation: "This HikariSub doesn't offer that tool.",
};

const kDocumentHint = "Work on the active Document, or ask the user to attach this one with @.";

function text(value: unknown): CallToolResult {
    const content: Content[] = [{ type: "text", text: JSON.stringify(value) }];
    return isObject(value) ? { content, structuredContent: value } : { content };
}

function failure(message: string): CallToolResult {
    return { content: [{ type: "text", text: message }], isError: true };
}

function isObject(value: unknown): value is Record<string, unknown> {
    return typeof value === "object" && value !== null && !Array.isArray(value);
}

function notFoundHint(details: unknown): string {
    if (isObject(details)) {
        if ("setting" in details)
            return "Look the setting id up again, with settings_list.";
        if ("panel" in details)
            return "Look the panel id up again, with panels_list.";
        if ("command" in details)
            return "Look the command id up again, with search_commands.";
        if ("plugin" in details)
            return "Look the plugin id up again, with plugins_list.";
        if ("block" in details)
            return "Look the block id up again, with blocks_list.";
        if ("file" in details || "folder" in details)
            return "Look the file or folder handle up again, with files_list.";
    }
    return kHints.not_found!;
}

/** An error as the model reads it: what happened and what to do next. */
function worded(tool: string, error: unknown, catalogue: Catalogue): string {
    if (!(error instanceof RpcError))
        return `${tool} failed: ${error instanceof Error ? error.message : String(error)}`;
    if (error.code === ErrorCode.requestCancelled)
        return `${tool} was cancelled.`;
    if (error.code !== ErrorCode.hikariApi || !isObject(error.data))
        return `HikariSub couldn't run ${tool}: ${error.message}`;
    const code = String(error.data.code);
    const details = error.data.data;
    const hint = code === "not_granted" && isObject(details) && "document" in details
        ? kDocumentHint
        : code === "not_found"
            ? notFoundHint(details)
            : kHints[code];
    const current = code === "stale_revision" && isObject(details) && typeof details.current === "number"
        ? `It is now at revision ${details.current}.` : undefined;
    return [catalogue.forModel(error.message), current, hint].filter(Boolean).join(" ");
}

function words(query: string): string[] {
    return query.toLowerCase().split(/[^\p{L}\p{N}]+/u).filter(Boolean);
}

/** A word in a tool's name counts for more than any number of words in its description. */
const kNameWeight = 100;

/** How many of `wanted` occur in `haystack`. */
function score(wanted: string[], haystack: string): number {
    const lower = haystack.toLowerCase().replaceAll("_", " ");
    return wanted.filter((word) => lower.includes(word)).length;
}

function frame(result: VideoFrameResult): CallToolResult {
    const png = pngFromBgra(result.width, result.height, Buffer.from(result.data, "base64"));
    const { frame, crop, width, height } = result;
    const structuredContent = { frame, crop, width, height };
    return {
        content: [
            { type: "text", text: JSON.stringify(structuredContent) },
            { type: "image", data: Buffer.from(png).toString("base64"), mimeType: "image/png" },
        ],
        structuredContent,
    };
}

type Rect = VideoFrameResult["crop"];

/** `ink` grown on every side by a quarter of its longer side, and by 32 px at least. */
function around(ink: Rect): Rect {
    const margin = Math.max(32, Math.ceil(Math.max(ink.width, ink.height) / 4));
    const x = Math.max(0, ink.x - margin), y = Math.max(0, ink.y - margin);
    return { x, y, width: ink.x + ink.width + margin - x, height: ink.y + ink.height + margin - y };
}

export const kExternalMcpAllowedWriteOperations: ReadonlySet<OperationName> = new Set([
    "document.apply",
    "hss.patch",
    "project.open_document",
    "document.reload",
]);

export const kExternalMcpDryRunOnlyOperations: ReadonlySet<OperationName> = new Set([
    "document.export",
    "document.resample",
    "fonts.collect",
    "timing.snap_to_keyframes",
    "timing.fix_overlaps",
    "timing.apply_lead",
    "motion.apply_tracking",
    "node.trace_image",
]);

function allowedInExternalMcp(entry: Entry): boolean {
    if (entry.tool.annotations.readOnlyHint || entry.tool.name === "document_script")
        return true;
    return entry.operation !== undefined && (
        kExternalMcpAllowedWriteOperations.has(entry.operation)
        || kExternalMcpDryRunOnlyOperations.has(entry.operation)
    );
}

export interface ToolSetOptions {
    onFocusHint?: (hint: UiFocusHint) => void;
    worker?: string;
    externalMcp?: boolean;
}

export type ToolSetFocusOptions = ToolSetOptions;

/**
 * Hikari's tools for one conversation: the core tools, plus those search_tools found. Every call goes into HA1
 * through `_hikari/api.call`, which validates it and scopes it; errors come back as text for the model.
 */
export class ToolSet {
    private readonly entries: readonly Entry[];
    private readonly offered: Set<string>;
    private readonly byName: Map<string, Entry>;
    private readonly externalMcp: boolean;
    /** The model's: the agent sets it from the provider's wire with kImageBudgets. */
    imageBudget: ImageBudget = kDefaultImageBudget;

    constructor(private readonly api: HikariCalls, private readonly catalogue: Catalogue = kCatalogue,
        private readonly sources: readonly ToolSource[] | (() => readonly ToolSource[]) = [],
        private readonly focus?: ToolSetOptions) {
        this.externalMcp = focus?.externalMcp === true;
        this.entries = this.externalMcp ? catalogue.entries.filter(allowedInExternalMcp) : catalogue.entries;
        this.offered = new Set(this.entries.filter((e) => e.group === "core").map((e) => e.tool.name));
        this.byName = new Map(this.entries.map((e) => [e.tool.name, e]));
    }

    /** The tools to offer now, or `all` of them. */
    list(all = false): Tool[] {
        const search = this.catalogue.searchToolsTool(
            this.liveSources().map(({ group, description }) => ({ group, description })));
        return [
            ...this.entries.filter((e) => all || this.offered.has(e.tool.name))
                .map((e) => (e.tool.name === "search_tools" ? search : e.tool)),
            ...this.sourceTools().filter(([tool, source]) => all || source.offered || this.offered.has(tool.name))
                .map(([tool]) => tool),
        ];
    }

    /** All valid group names (including `core` and live ToolSources). */
    availableGroups(): string[] {
        return [...new Set([
            ...this.entries.map((e) => e.group as string),
            ...this.allSources().filter((s) => this.toolsOf(s).length > 0).map((s) => s.group),
        ])];
    }

    has(name: string): boolean {
        return this.byName.has(name) || this.sourceOf(name) !== undefined;
    }

    async call(name: string, args: unknown, context?: ToolCallContext): Promise<CallToolResult> {
        const entry = this.byName.get(name);
        const source = entry ? undefined : this.sourceOf(name);
        if (!entry && !source)
            return failure(`No tool is named "${name}". search_tools finds more tools.`);
        const params = args ?? {};
        if (!isObject(params))
            return failure(`${name} takes a JSON object of arguments.`);
        if (source)
            return source.call(name, params, context).catch((error: unknown) => failure(worded(name, error, this.catalogue)));
        if (this.externalMcp && entry!.operation !== undefined) {
            if (kExternalMcpDryRunOnlyOperations.has(entry!.operation) && params.dryRun !== true)
                return failure(`Over external MCP, ${name} is limited to read-only previews; pass dryRun: true.`);
            if (entry!.operation === "document.reload" && params.force === true)
                return failure("Over external MCP, document_reload only reloads unmodified tabs (force: true is not allowed).");
        }
        try {
            if (name === "search_tools")
                return this.searchTools(params);
            if (name === "search_commands")
                return await this.searchCommands(params, context?.signal);
            if (name === "document_script")
                return await runDocumentScript(this.api, params, context?.signal);
            if (entry!.operation === "video.frame") {
                const rendered = await this.videoFrame(name, params, context?.signal);
                this.emitFocus(entry!.operation, params, rendered.structuredContent);
                return rendered;
            }
            if (entry!.operation === "media.extract_audio")
                return await this.extractAudio(params, context);
            if (entry!.operation === "media.burn_clip")
                return await this.burnClip(params, context);
            if (entry!.operation === "mux.cut" || entry!.operation === "mux.run")
                return await this.runMux(entry!.operation, params, context);
            if (entry!.operation === "align.run") {
                context?.reportProgress(0, 1, "Running forced aligner...");
                const aligned = await this.api.call("align.run", params as never, context?.signal);
                context?.reportProgress(1, 1, "Forced alignment complete.");
                this.emitFocus(entry!.operation, params, aligned);
                return text(aligned);
            }
            const raw = await this.api.call(entry!.operation!, params as never, context?.signal);
            this.emitFocus(entry!.operation!, params, raw);
            return text(raw);
        } catch (error) {
            return failure(worded(name, error, this.catalogue));
        }
    }

    private emitFocus(operation: OperationName, params: Record<string, unknown>, result: unknown): void {
        if (!this.focus?.onFocusHint)
            return;
        const hint = focusHintFromToolCall(operation, params, result, this.focus.worker);
        if (hint)
            this.focus.onFocusHint(hint);
    }

    private async videoFrame(name: string, params: Record<string, unknown>, signal?: AbortSignal): Promise<CallToolResult> {
        const { full, ...asked } = params;
        if (full !== undefined && typeof full !== "boolean")
            return failure(`${name}: full must be true or false.`);
        const call: Record<string, unknown> = { ...asked, maxPixels: this.imageBudget.maxPixels };
        if (asked.maxEdge === undefined || typeof asked.maxEdge === "number")
            call.maxEdge = Math.min((asked.maxEdge as number | undefined) ?? 1024, this.imageBudget.maxEdge);
        if (!full && asked.crop === undefined) {
            const where = Object.fromEntries(["frame", "document", "line"].filter((key) => key in asked).map((key) => [key, asked[key]]));
            const ink = await this.api.call("video.ink_bounds", where as never, signal).catch((error: unknown) => {
                if (error instanceof RpcError && isObject(error.data) && error.data.code === "unavailable")
                    return undefined;
                throw error;
            });
            if (ink?.bounds) {
                call.frame = ink.frame;
                call.crop = around(ink.bounds);
            }
        }
        return frame(await this.api.call("video.frame", call as never, signal));
    }

    private async extractAudio(params: Record<string, unknown>, context?: ToolCallContext): Promise<CallToolResult> {
        context?.reportProgress(0, 100, "Extracting audio clip...");
        const res = await this.api.call("media.extract_audio", params as never, context?.signal);
        context?.reportProgress(100, 100, "Audio clip ready");
        const { data, ...meta } = res;
        const content: Content[] = [
            { type: "text", text: JSON.stringify(meta) },
            resourceLinkContent({
                uri: res.uri,
                name: `${res.clipId}.${res.format}`,
                title: "Extracted audio clip",
                mimeType: res.mimeType,
                size: res.bytes,
            }),
        ];
        if (typeof data === "string" && data.length > 0)
            content.push(audioContent(data, res.mimeType));
        return { content, structuredContent: meta as Record<string, unknown> };
    }

    private async burnClip(params: Record<string, unknown>, context?: ToolCallContext): Promise<CallToolResult> {
        context?.reportProgress(0, 100, "Burning subtitle preview clip...");
        const res = await this.api.call("media.burn_clip", params as never, context?.signal);
        context?.reportProgress(100, 100, "Preview clip ready");
        const content: Content[] = [
            { type: "text", text: JSON.stringify(res) },
            resourceLinkContent({
                uri: res.uri,
                name: `${res.clipId}.${res.format}`,
                title: "Burned subtitle preview clip",
                mimeType: res.mimeType,
                size: res.bytes,
            }),
        ];
        return { content, structuredContent: res as unknown as Record<string, unknown> };
    }

    private async runMux(operation: "mux.cut" | "mux.run", params: Record<string, unknown>,
        context?: ToolCallContext): Promise<CallToolResult> {
        context?.reportProgress(0, 100, operation === "mux.cut" ? "Cutting and muxing MKV segment..." : "Muxing MKV...");
        const res = await this.api.call(operation, params as never, context?.signal);
        context?.reportProgress(100, 100, "Mux complete");
        return text(res);
    }

    private searchTools(params: Record<string, unknown>): CallToolResult {
        const { query, group } = params;
        if (query !== undefined && (typeof query !== "string" || query.length === 0))
            return failure("search_tools: query must be words to look for.");
        if (group !== undefined && (typeof group !== "string" || !this.groups().includes(group)))
            return failure(`search_tools: group must be one of ${this.groups().join(", ")}.`);
        if (query === undefined && group === undefined)
            return failure("search_tools needs a query, a group or both.");
        const wanted = words((query as string | undefined) ?? "");
        const candidates: [Tool, string, boolean][] = [
            ...this.entries.filter((e) => e.group !== "core").map((e): [Tool, string, boolean] => [e.tool, e.group, false]),
            ...this.sourceTools().map(([tool, source]): [Tool, string, boolean] => [tool, source.group, source.offered === true]),
        ];
        const ranked = candidates
            .filter(([, g]) => group === undefined || g === group)
            .map(([tool, g, upFront]): [Tool, boolean, number] => [tool, upFront, score(wanted, tool.name) * kNameWeight +
                score(wanted, `${tool.name} ${tool.description} ${g}`)])
            .filter(([, , s]) => wanted.length === 0 || s > 0)
            .sort(([a, , sa], [b, , sb]) => sb - sa || a.name.localeCompare(b.name));
        const matched = wanted.length === 0 && group !== undefined ? ranked : ranked.slice(0, 10);
        if (matched.length === 0)
            return failure(`No tool matches. The groups are ${this.groups().join(", ")}.`);
        const found = matched.filter(([, upFront]) => !upFront).map(([tool]) => tool);
        const offered = matched.filter(([, upFront]) => upFront).map(([tool]) => tool.name);
        for (const tool of found)
            this.offered.add(tool.name);
        return text({
            tools: found.map(({ name, description, inputSchema, outputSchema, annotations }) => ({
                name,
                description,
                inputSchema,
                ...(outputSchema ? { outputSchema } : {}),
                annotations,
            })),
            ...(offered.length ? { alreadyOffered: offered } : {}),
        });
    }

    private async searchCommands(params: Record<string, unknown>, signal?: AbortSignal): Promise<CallToolResult> {
        const { query, window, limit = 20 } = params;
        if (typeof query !== "string" || words(query).length === 0)
            return failure("search_commands: query must be words to look for, such as \"save\".");
        if (typeof limit !== "number" || !Number.isInteger(limit) || limit < 1 || limit > 100)
            return failure("search_commands: limit must be an integer from 1 to 100.");
        const listed: CommandsListResult = await this.api.call("commands.list",
            window === undefined ? {} : { window } as Operations["commands.list"]["params"], signal);
        const wanted = words(query);
        const matches = listed.commands.filter((c) => score(wanted, `${c.command} ${c.name}`) === wanted.length);
        return text({ commands: matches.slice(0, limit), total: matches.length });
    }

    private groups(): string[] {
        return [...[...new Set(this.entries.map((e) => e.group as string))].filter((g) => g !== "core"),
            ...this.allSources().filter((s) => this.toolsOf(s).length > 0).map((s) => s.group)];
    }

    private allSources(): readonly ToolSource[] {
        return typeof this.sources === "function" ? this.sources() : this.sources;
    }

    private toolsOf(source: ToolSource): Tool[] {
        const tools = source.tools();
        return this.externalMcp ? tools.filter((t) => t.annotations.readOnlyHint) : tools;
    }

    private liveSources(): ToolSource[] {
        return this.allSources().filter((s) => !s.offered && this.toolsOf(s).length > 0);
    }

    private sourceTools(): [Tool, ToolSource][] {
        return this.allSources().flatMap((source) => this.toolsOf(source).map((tool): [Tool, ToolSource] => [tool, source]));
    }

    private sourceOf(name: string): ToolSource | undefined {
        return this.sourceTools().find(([tool]) => tool.name === name)?.[1];
    }
}
