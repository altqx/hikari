import type { Readable, Writable } from "node:stream";

import { type AgentModelInfo, ErrorCode, promptEffort, type SessionNewParams, type SessionPromptParams, type SessionPromptResult,
    type SessionStopReason, type SessionSteerParams, type SessionSteerResult, type SessionUpdate,
    type ToolCallKind } from "../protocol";
import type { ErrorData, ErrorKind, Part, ReasoningEffort, Usage } from "../providers/types";
import { RpcError } from "../rpc";
import { withSkills, type Skills } from "../skills/skills";

export const kCodexServer = "hikari";

export interface CodexProcess {
    readonly stdin: Writable;
    readonly stdout: Readable;
    readonly stderr?: Readable;
    on(event: "exit", listener: () => void): unknown;
    on(event: "error", listener: (error: Error) => void): unknown;
    kill(): boolean;
}

export interface CodexDeps {
    /** Qt starts `codex app-server` with Hikari's tools on a channel for this session. */
    spawn: (session: string) => CodexProcess;
    kindOf: (tool: string) => ToolCallKind;
    send: (update: SessionUpdate) => void;
    version: string;
    /** The session's skills, whose catalogue joins the developer instructions. */
    skills?: Skills;
}

interface Breakdown {
    inputTokens: number;
    cachedInputTokens: number;
    cacheWriteInputTokens: number;
    outputTokens: number;
}

type Item = { type: string; id: string } & Record<string, unknown>;

interface CodexModel {
    id: string;
    model?: string;
    displayName?: string;
    hidden?: boolean;
    isDefault?: boolean;
}

const kModelPages = 10;
const kStderrLines = 20;

const kCodexErrorKinds: Record<string, ErrorKind> = {
    unauthorized: "unauthorized",
    usageLimitExceeded: "rateLimited",
    badRequest: "rejected",
    contextWindowExceeded: "rejected",
    httpConnectionFailed: "network",
    responseStreamConnectionFailed: "network",
    responseStreamDisconnected: "network",
    internalServerError: "server",
};

/** A failed Codex turn, with Codex's own message for the user. */
export class CodexFailure extends Error {
    constructor(message: string, readonly kind: ErrorKind = "server") {
        super(message);
    }

    get data(): ErrorData {
        return { kind: this.kind, httpStatus: 0, detail: this.message };
    }
}

export function codexErrorKind(info: unknown): ErrorKind {
    const name = typeof info === "string" ? info
        : info && typeof info === "object" ? Object.keys(info)[0] : undefined;
    return (name && kCodexErrorKinds[name]) || "server";
}

/** Drops what may carry a secret before a line of Codex's stderr is kept. */
export function redacted(line: string): string {
    return line
        .replace(/\b(authorization|cookie|set-cookie|x-api-key|api[-_]?key|token|access_token|refresh_token|id_token)(["']?\s*[:=]\s*)((?:bearer|basic)\s+)?("[^"]*"|'[^']*'|[^\s,;]+)/gi, "$1$2$3<redacted>")
        .replace(/\b(bearer|basic)\s+(?!<redacted>)[^\s"',;]+/gi, "$1 <redacted>")
        .replace(/\beyJ[\w-]+\.[\w-]+(\.[\w-]+)?/g, "<redacted>")
        .replace(/(\w+:\/\/[^\s?#"']*)\?[^\s#"']*/g, "$1?<redacted>")
        .replace(/[A-Za-z0-9_\-+=]{40,}/g, "<redacted>");
}

interface Turn {
    id?: string;
    done: (result: SessionStopReason | Error) => void;
    cancelled: boolean;
    streamed: Set<string>;
}

/** Codex's app-server speaks JSON-RPC without the `jsonrpc` member, one message per line. */
class Lines {
    private next = 1;
    private buffered: Buffer[] = [];
    private readonly pending = new Map<number, { resolve: (r: unknown) => void; reject: (e: Error) => void }>();
    private readonly notifications = new Map<string, (params: unknown) => void>();
    private readonly requests = new Map<string, (params: unknown) => unknown>();

    constructor(private readonly write: (line: string) => void) {}

    onNotification(method: string, handler: (params: unknown) => void): void {
        this.notifications.set(method, handler);
    }

    onRequest(method: string, handler: (params: unknown) => unknown): void {
        this.requests.set(method, handler);
    }

    request(method: string, params: unknown): Promise<unknown> {
        const id = this.next++;
        return new Promise((resolve, reject) => {
            this.pending.set(id, { resolve, reject });
            this.write(JSON.stringify({ id, method, params }) + "\n");
        });
    }

    notify(method: string): void {
        this.write(JSON.stringify({ method }) + "\n");
    }

    feed(chunk: Buffer): void {
        let start = 0;
        for (let newline = chunk.indexOf(0x0a); newline >= 0; newline = chunk.indexOf(0x0a, start)) {
            this.buffered.push(chunk.subarray(start, newline));
            start = newline + 1;
            const line = Buffer.concat(this.buffered).toString("utf8");
            this.buffered = [];
            try {
                this.receive(JSON.parse(line) as Record<string, unknown>);
            } catch {
                continue;
            }
        }
        if (start < chunk.length)
            this.buffered.push(chunk.subarray(start));
    }

    close(error: Error): void {
        for (const entry of this.pending.values())
            entry.reject(error);
        this.pending.clear();
    }

    private receive(message: Record<string, unknown>): void {
        const { id, method } = message;
        if (typeof method !== "string") {
            const entry = typeof id === "number" ? this.pending.get(id) : undefined;
            if (!entry)
                return;
            this.pending.delete(id as number);
            const error = message.error as { message?: string } | undefined;
            return error ? entry.reject(new Error(error.message ?? "Codex refused")) : entry.resolve(message.result);
        }
        if (id === undefined)
            return this.notifications.get(method)?.(message.params);
        const handler = this.requests.get(method);
        const answer = handler
            ? { id, result: handler(message.params) }
            : { id, error: { code: ErrorCode.methodNotFound, message: `HikariSub doesn't answer ${method}` } };
        this.write(JSON.stringify(answer) + "\n");
    }
}

const kZero: Breakdown = { inputTokens: 0, cachedInputTokens: 0, cacheWriteInputTokens: 0, outputTokens: 0 };

type UserInput = { type: "text"; text: string; text_elements: never[] } | { type: "image"; url: string };

function input(parts: Part[]): UserInput[] {
    return parts.flatMap((part): UserInput[] => {
        if (part.type === "text")
            return [{ type: "text" as const, text: part.text, text_elements: [] }];
        if (part.type === "image")
            return [{ type: "image" as const, url: `data:${part.mediaType};base64,${part.base64}` }];
        return [];
    });
}

function usage(now: Breakdown, before: Breakdown): Usage {
    return {
        inputTokens: now.inputTokens - before.inputTokens,
        outputTokens: now.outputTokens - before.outputTokens,
        cachedInputTokens: now.cachedInputTokens - before.cachedInputTokens,
        cacheWriteTokens: now.cacheWriteInputTokens - before.cacheWriteInputTokens,
        cacheWriteHourTokens: 0,
    };
}

function resultText(result: unknown): string {
    const blocks = (result as { content?: unknown } | null)?.content;
    if (!Array.isArray(blocks))
        return "";
    return blocks.flatMap((b) => (b?.type === "text" && typeof b.text === "string" ? [b.text] : [])).join("\n");
}

/** A thread on the user's own Codex, through `codex app-server`, with Hikari's tools as its only MCP server. */
export class CodexSession {
    private process?: CodexProcess;
    private peer?: Lines;
    private ready?: Promise<void>;
    private thread?: string;
    private turn?: Turn;
    private total: Breakdown = kZero;
    private atTurnStart: Breakdown = kZero;
    private readonly calls = new Set<string>();
    private model: string;
    private effort?: ReasoningEffort;
    private running?: string;
    private stderr: string[] = [];
    private stderrAfterFailure = false;

    constructor(readonly id: string, private readonly params: SessionNewParams, private readonly deps: CodexDeps) {
        this.model = params.model.model;
        this.effort = params.reasoningEffort;
    }

    async models(): Promise<AgentModelInfo[]> {
        await this.start();
        return (await this.listed()).map((m) => ({ id: m.model || m.id, name: m.displayName || m.model || m.id }));
    }

    private async listed(): Promise<CodexModel[]> {
        const out: CodexModel[] = [];
        let cursor: string | null = null;
        for (let page = 0; page < kModelPages; ++page) {
            const listed = await this.peer!.request("model/list", { includeHidden: false, cursor }) as
                { data?: CodexModel[]; nextCursor?: string | null } | null;
            out.push(...(listed?.data ?? []).filter((m) => !m.hidden));
            cursor = listed?.nextCursor ?? null;
            if (!cursor)
                break;
        }
        return out;
    }

    useModel(model: string): void {
        this.model = model;
    }

    private async turnModel(): Promise<{ model?: string }> {
        if (this.running === this.model)
            return {};
        if (this.model)
            return { model: this.model };
        const fallback = (await this.listed()).find((m) => m.isDefault);
        return fallback ? { model: fallback.model || fallback.id } : {};
    }

    async prompt(params: SessionPromptParams): Promise<SessionPromptResult> {
        if (this.turn)
            throw new RpcError(ErrorCode.busy, "A turn is already running in this session");
        const result = new Promise<SessionStopReason | Error>((done) =>
            (this.turn = { done, cancelled: false, streamed: new Set() }));
        const turn = this.turn!;
        this.stderrAfterFailure = false;
        this.effort = promptEffort(params, this.effort);
        try {
            await this.start();
            this.deps.send({ sessionUpdate: "history", message: { author: "user", parts: params.prompt } });
            this.atTurnStart = this.total;
            const model = this.model;
            const override = await this.turnModel();
            this.running = undefined;
            const started = await this.peer!.request("turn/start", { threadId: this.thread, input: input(params.prompt),
                ...override, ...(this.effort ? { effort: this.effort } : {}) }) as { turn: { id: string } };
            this.running = model;
            turn.id = started.turn.id;
            if (turn.cancelled && this.turn === turn)
                this.interrupt(turn);
        } catch (error) {
            if (this.turn === turn)
                this.finish(error instanceof Error ? error : new Error(String(error)));
        }
        const stop = await result;
        if (stop instanceof Error) {
            const failure = stop instanceof CodexFailure ? stop : new CodexFailure(stop.message);
            throw new RpcError(ErrorCode.providerFailed, failure.message, failure.data);
        }
        return { stopReason: stop };
    }

    async steer(params: SessionSteerParams): Promise<SessionSteerResult> {
        const turn = this.turn;
        if (!turn?.id || !this.peer)
            return { taken: false };
        try {
            await this.peer.request("turn/steer", { threadId: this.thread, input: input(params.prompt),
                expectedTurnId: turn.id });
            this.deps.send({ sessionUpdate: "history", message: { author: "user", parts: params.prompt } });
            return { taken: true };
        } catch {
            return { taken: false };
        }
    }

    takesToolCalls(): boolean {
        return this.turn !== undefined && !this.turn.cancelled;
    }

    cancel(): void {
        if (!this.turn)
            return;
        this.turn.cancelled = true;
        this.interrupt(this.turn);
    }

    close(): void {
        this.cancel();
        this.process?.kill();
        this.ended();
    }

    private interrupt(turn: Turn): void {
        if (turn.id)
            void this.peer?.request("turn/interrupt", { threadId: this.thread, turnId: turn.id }).catch(() => {});
    }

    private start(): Promise<void> {
        return this.ready ??= this.open().catch((error: unknown) => {
            this.process?.kill();
            this.ended();
            throw error;
        });
    }

    private async open(): Promise<void> {
        const process = this.deps.spawn(this.id);
        const peer = new Lines((line) => process.stdin.write(line));
        this.process = process;
        this.peer = peer;
        process.stdout.on("data", (chunk: Buffer) => peer.feed(chunk));
        process.stderr?.on("data", (chunk: Buffer) => this.keepStderr(chunk));
        process.on("exit", () => this.ended(process));
        process.on("error", (error) => this.ended(process, error));
        this.listen(peer);
        await peer.request("initialize", { clientInfo: { name: "hikarisub", title: "HikariSub", version: this.deps.version },
            capabilities: { experimentalApi: false, requestAttestation: false } });
        peer.notify("initialized");
        const model = this.model || undefined;
        const system = this.deps.skills ? await withSkills(this.params.system, this.deps.skills) : this.params.system;
        const settings = { ...(model ? { model } : {}), ...(system ? { developerInstructions: system } : {}) };
        const opened = this.thread
            ? await peer.request("thread/resume", { threadId: this.thread, ...settings })
            : await peer.request("thread/start", settings);
        this.thread = (opened as { thread: { id: string } }).thread.id;
        this.running = this.model;
    }

    private listen(peer: Lines): void {
        peer.onNotification("item/agentMessage/delta", (p) => {
            const { itemId, delta } = p as { itemId: string; delta: string };
            this.turn?.streamed.add(itemId);
            this.deps.send({ sessionUpdate: "agent_message_chunk", content: { type: "text", text: delta } });
        });
        peer.onNotification("item/started", (p) => this.itemStarted((p as { item: Item }).item));
        peer.onNotification("item/completed", (p) => this.itemCompleted((p as { item: Item }).item));
        peer.onNotification("thread/tokenUsage/updated", (p) => {
            this.total = (p as { tokenUsage: { total: Breakdown } }).tokenUsage.total;
        });
        peer.onNotification("turn/completed", (p) => {
            const { turn } = p as {
                turn: { id: string; status: string; error: { message: string; codexErrorInfo?: unknown } | null };
            };
            if (!this.turn || (this.turn.id && this.turn.id !== turn.id))
                return;
            this.deps.send({ sessionUpdate: "usage", usage: usage(this.total, this.atTurnStart) });
            if (turn.status === "interrupted" || this.turn.cancelled)
                return this.finish("cancelled");
            if (turn.status === "completed")
                return this.finish("end_turn");
            this.finish(new CodexFailure(turn.error?.message ?? "Codex's turn failed", codexErrorKind(turn.error?.codexErrorInfo)));
        });
        peer.onRequest("mcpServer/elicitation/request", () => ({ action: "decline", content: null }));
    }

    private itemStarted(item: Item): void {
        if (item.type !== "mcpToolCall" && item.type !== "commandExecution" && item.type !== "fileChange")
            return;
        const ours = item.type === "mcpToolCall" && item.server === kCodexServer;
        const title = ours ? String(item.tool) : item.type === "commandExecution" ? String(item.command) : "fileChange";
        this.calls.add(item.id);
        this.deps.send({ sessionUpdate: "tool_call", toolCallId: item.id, title,
            kind: ours ? this.deps.kindOf(title) : "other", status: "in_progress",
            rawInput: item.type === "mcpToolCall" ? item.arguments : {} });
    }

    private itemCompleted(item: Item): void {
        if (item.type === "agentMessage" && typeof item.text === "string" && item.text) {
            if (!this.turn?.streamed.has(item.id))
                this.deps.send({ sessionUpdate: "agent_message_chunk", content: { type: "text", text: item.text } });
            this.deps.send({ sessionUpdate: "history", message: { author: "assistant", parts: [{ type: "text", text: item.text }] } });
            return;
        }
        if (!this.calls.delete(item.id))
            return;
        const failed = item.status !== "completed";
        const text = item.type === "mcpToolCall"
            ? (item.error as { message?: string } | null)?.message ?? resultText(item.result)
            : "";
        this.deps.send({ sessionUpdate: "tool_call_update", toolCallId: item.id, status: failed ? "failed" : "completed",
            content: [{ type: "content", content: { type: "text", text } }] });
    }

    private ended(process?: CodexProcess, error?: Error): void {
        if (process && process !== this.process)
            return;
        this.peer?.close(error ?? new Error("Codex ended the session"));
        this.process = undefined;
        this.peer = undefined;
        this.ready = undefined;
        if (this.turn)
            this.finish(error ?? new Error("Codex ended the session"));
    }

    private keepStderr(chunk: Buffer): void {
        const lines = chunk.toString("utf8").split(/\r?\n/).filter((l) => l.trim()).map(redacted);
        if (this.stderrAfterFailure) {
            if (lines.length)
                console.error(lines.join("\n"));
            return;
        }
        this.stderr.push(...lines);
        this.stderr.splice(0, Math.max(0, this.stderr.length - kStderrLines));
    }

    private finish(stop: SessionStopReason | Error): void {
        const turn = this.turn;
        this.turn = undefined;
        if (stop instanceof Error) {
            console.error([`Codex turn failed: ${redacted(stop.message)}`, ...this.stderr].join("\n"));
            this.stderr = [];
            this.stderrAfterFailure = true;
        }
        for (const call of this.calls)
            this.deps.send({ sessionUpdate: "tool_call_update", toolCallId: call, status: "failed", content: [] });
        this.calls.clear();
        turn?.done(stop);
    }
}
