import { randomBytes } from "node:crypto";
import { RpcError } from "../rpc";
import type { CallToolResult } from "../tools/toolset";
import { McpError } from "./errors";

export const kRelatedTaskMeta = "io.modelcontextprotocol/related-task";

export type McpTaskStatus = "working" | "input_required" | "completed" | "failed" | "cancelled";

export interface McpTask {
    taskId: string;
    status: McpTaskStatus;
    statusMessage?: string;
    createdAt: string;
    lastUpdatedAt: string;
    ttl: number | null;
    pollInterval?: number;
}

export interface CreateTaskResult {
    task: McpTask;
}

export interface TaskRunContext {
    readonly taskId: string;
    readonly signal: AbortSignal;
    reportProgress(progress: number, total?: number, message?: string): void;
}

export interface TimerHandle {
    cancel(): void;
}

export interface TaskRuntimeOptions {
    maxActive?: number;
    maxHistory?: number;
    defaultTtlMs?: number;
    maxTtlMs?: number;
    defaultTimeoutMs?: number;
    pollIntervalMs?: number;
    now?: () => number;
    schedule?: (fn: () => void, ms: number) => TimerHandle;
}

export interface CreateTaskOptions {
    ttl?: number;
    progressToken?: string | number;
}

interface Waiter {
    resolve: (value: Record<string, unknown>) => void;
    reject: (error: unknown) => void;
    cleanup?: () => void;
}

interface TaskRecord {
    task: McpTask;
    controller: AbortController;
    progressToken?: string | number;
    result?: CallToolResult;
    expiresAt?: number;
    timeoutTimer?: TimerHandle;
    ttlTimer?: TimerHandle;
    waiters: Waiter[];
}

const kDefaultMaxActive = 16;
const kDefaultMaxHistory = 64;
const kDefaultTtlMs = 300_000;
const kDefaultMaxTtlMs = 1_800_000;
const kDefaultTimeoutMs = 600_000;
const kDefaultPollIntervalMs = 500;

function isTerminal(status: McpTaskStatus): boolean {
    return status === "completed" || status === "failed" || status === "cancelled";
}

function unref(timer: ReturnType<typeof setTimeout>): ReturnType<typeof setTimeout> {
    if (typeof timer === "object" && timer !== null && "unref" in timer && typeof timer.unref === "function")
        timer.unref();
    return timer;
}

function defaultSchedule(fn: () => void, ms: number): TimerHandle {
    const timer = unref(setTimeout(fn, ms));
    return { cancel: () => clearTimeout(timer) };
}

function firstText(result: CallToolResult): string | undefined {
    const block = result.content.find((c) => c.type === "text");
    return block && block.type === "text" && block.text ? block.text.slice(0, 240) : undefined;
}

/** Session-scoped runtime for MCP `io.modelcontextprotocol/tasks`. */
export class TaskManager {
    private readonly records = new Map<string, TaskRecord>();
    private readonly maxActive: number;
    private readonly maxHistory: number;
    private readonly defaultTtlMs: number;
    private readonly maxTtlMs: number;
    private readonly defaultTimeoutMs: number;
    private readonly pollIntervalMs: number;
    private readonly now: () => number;
    private readonly schedule: (fn: () => void, ms: number) => TimerHandle;
    private nextSeq = 1;
    private disposed = false;

    constructor(private readonly notify: (message: Record<string, unknown>) => void, options: TaskRuntimeOptions = {}) {
        this.maxActive = options.maxActive ?? kDefaultMaxActive;
        this.maxHistory = options.maxHistory ?? kDefaultMaxHistory;
        this.defaultTtlMs = options.defaultTtlMs ?? kDefaultTtlMs;
        this.maxTtlMs = options.maxTtlMs ?? kDefaultMaxTtlMs;
        this.defaultTimeoutMs = options.defaultTimeoutMs ?? kDefaultTimeoutMs;
        this.pollIntervalMs = options.pollIntervalMs ?? kDefaultPollIntervalMs;
        this.now = options.now ?? (() => Date.now());
        this.schedule = options.schedule ?? defaultSchedule;
    }

    create(run: (ctx: TaskRunContext) => Promise<CallToolResult>, options: CreateTaskOptions = {}): CreateTaskResult {
        if (this.disposed)
            throw new RpcError(McpError.internalError, "Session closed");
        const ttl = this.resolveTtl(options.ttl);
        this.pruneExpired();
        if (this.activeCount() >= this.maxActive)
            throw new RpcError(McpError.invalidRequest, `Too many running tasks (limit ${this.maxActive})`);
        this.evictIfFull();

        const nowIso = new Date(this.now()).toISOString();
        const taskId = `task-${this.nextSeq++}-${randomBytes(4).toString("hex")}`;
        const task: McpTask = {
            taskId,
            status: "working",
            createdAt: nowIso,
            lastUpdatedAt: nowIso,
            ttl,
            pollInterval: this.pollIntervalMs,
        };
        const record: TaskRecord = {
            task,
            controller: new AbortController(),
            progressToken: options.progressToken,
            waiters: [],
        };
        this.records.set(taskId, record);

        if (this.defaultTimeoutMs > 0) {
            record.timeoutTimer = this.schedule(() => {
                if (isTerminal(record.task.status))
                    return;
                record.controller.abort(new Error("Task timed out"));
                this.finish(record, "failed", { content: [{ type: "text", text: "Task timed out." }], isError: true },
                    "Task timed out");
            }, this.defaultTimeoutMs);
        }

        const ctx: TaskRunContext = {
            taskId,
            signal: record.controller.signal,
            reportProgress: (progress, total, message) => this.progress(record, progress, total, message),
        };

        void Promise.resolve()
            .then(() => run(ctx))
            .then((result) => {
                if (this.disposed || isTerminal(record.task.status))
                    return;
                const status: McpTaskStatus = result.isError ? "failed" : "completed";
                this.finish(record, status, result, result.isError ? firstText(result) : undefined);
            })
            .catch((error: unknown) => {
                if (this.disposed || isTerminal(record.task.status))
                    return;
                const message = error instanceof Error ? error.message : String(error);
                this.finish(record, "failed", { content: [{ type: "text", text: message }], isError: true }, message);
            });

        return { task: this.snapshot(record.task) };
    }

    get(taskId: string): McpTask {
        this.pruneExpired();
        const record = this.records.get(taskId);
        if (!record)
            throw new RpcError(McpError.invalidParams, `Unknown task: ${taskId}`);
        return this.snapshot(record.task);
    }

    list(): { tasks: McpTask[] } {
        this.pruneExpired();
        return { tasks: [...this.records.values()].map((r) => this.snapshot(r.task)) };
    }

    cancel(taskId: string): McpTask {
        this.pruneExpired();
        const record = this.records.get(taskId);
        if (!record)
            throw new RpcError(McpError.invalidParams, `Unknown task: ${taskId}`);
        if (isTerminal(record.task.status))
            throw new RpcError(McpError.invalidParams, `Cannot cancel task in terminal status: ${record.task.status}`);
        record.controller.abort(new Error("Task cancelled"));
        this.finish(record, "cancelled", undefined, "Task cancelled");
        return this.snapshot(record.task);
    }

    result(taskId: string, signal?: AbortSignal): Promise<Record<string, unknown>> {
        this.pruneExpired();
        const record = this.records.get(taskId);
        if (!record)
            return Promise.reject(new RpcError(McpError.invalidParams, `Unknown task: ${taskId}`));
        if (isTerminal(record.task.status))
            return this.terminalPayload(record);
        if (signal?.aborted)
            return Promise.reject(new RpcError(McpError.invalidRequest, "Request cancelled"));
        return new Promise((resolve, reject) => {
            const waiter: Waiter = { resolve, reject };
            if (signal) {
                const onAbort = () => {
                    const idx = record.waiters.indexOf(waiter);
                    if (idx !== -1)
                        record.waiters.splice(idx, 1);
                    reject(new RpcError(McpError.invalidRequest, "Request cancelled"));
                };
                signal.addEventListener("abort", onAbort, { once: true });
                waiter.cleanup = () => signal.removeEventListener("abort", onAbort);
            }
            record.waiters.push(waiter);
        });
    }

    dispose(): void {
        if (this.disposed)
            return;
        this.disposed = true;
        for (const record of this.records.values()) {
            record.timeoutTimer?.cancel();
            record.ttlTimer?.cancel();
            if (!isTerminal(record.task.status))
                record.controller.abort(new Error("Session closed"));
            for (const waiter of record.waiters.splice(0)) {
                waiter.cleanup?.();
                waiter.reject(new RpcError(McpError.internalError, "Session closed"));
            }
        }
        this.records.clear();
    }

    private progress(record: TaskRecord, progress: number, total: number | undefined, message: string | undefined): void {
        if (this.disposed || isTerminal(record.task.status))
            return;
        record.task.lastUpdatedAt = new Date(this.now()).toISOString();
        if (message !== undefined)
            record.task.statusMessage = message;
        this.emitStatus(record.task);
        if (record.progressToken !== undefined) {
            this.notify({
                jsonrpc: "2.0",
                method: "notifications/progress",
                params: {
                    progressToken: record.progressToken,
                    progress,
                    ...(total !== undefined ? { total } : {}),
                    ...(message !== undefined ? { message } : {}),
                    _meta: { [kRelatedTaskMeta]: { taskId: record.task.taskId } },
                },
            });
        }
    }

    private finish(record: TaskRecord, status: McpTaskStatus, result: CallToolResult | undefined, statusMessage?: string): void {
        record.timeoutTimer?.cancel();
        record.timeoutTimer = undefined;
        record.task.status = status;
        record.task.lastUpdatedAt = new Date(this.now()).toISOString();
        if (statusMessage !== undefined)
            record.task.statusMessage = statusMessage;
        record.result = result;
        this.emitStatus(record.task);
        this.scheduleTtl(record);

        const waiters = record.waiters.splice(0);
        for (const waiter of waiters) {
            waiter.cleanup?.();
            if (status === "cancelled") {
                waiter.reject(new RpcError(McpError.invalidRequest, "Task was cancelled"));
            } else {
                waiter.resolve(this.payloadOf(record));
            }
        }
    }

    private terminalPayload(record: TaskRecord): Promise<Record<string, unknown>> {
        if (record.task.status === "cancelled")
            return Promise.reject(new RpcError(McpError.invalidRequest, "Task was cancelled"));
        return Promise.resolve(this.payloadOf(record));
    }

    private payloadOf(record: TaskRecord): Record<string, unknown> {
        const res = record.result ?? { content: [] };
        return {
            ...res,
            _meta: { [kRelatedTaskMeta]: { taskId: record.task.taskId } },
        };
    }

    private emitStatus(task: McpTask): void {
        if (this.disposed)
            return;
        this.notify({
            jsonrpc: "2.0",
            method: "notifications/tasks/status",
            params: this.snapshot(task),
        });
    }

    private scheduleTtl(record: TaskRecord): void {
        if (record.task.ttl === null)
            return;
        const ttl = record.task.ttl;
        record.expiresAt = this.now() + ttl;
        if (ttl === 0) {
            this.records.delete(record.task.taskId);
            return;
        }
        record.ttlTimer = this.schedule(() => {
            this.records.delete(record.task.taskId);
        }, ttl);
    }

    private pruneExpired(): void {
        const current = this.now();
        for (const [id, record] of this.records) {
            if (record.expiresAt !== undefined && current >= record.expiresAt) {
                record.ttlTimer?.cancel();
                this.records.delete(id);
            }
        }
    }

    private activeCount(): number {
        let count = 0;
        for (const record of this.records.values())
            if (!isTerminal(record.task.status))
                count++;
        return count;
    }

    private evictIfFull(): void {
        while (this.records.size >= this.maxHistory) {
            let evicted = false;
            for (const [id, record] of this.records) {
                if (isTerminal(record.task.status)) {
                    record.ttlTimer?.cancel();
                    this.records.delete(id);
                    evicted = true;
                    break;
                }
            }
            if (!evicted)
                break;
        }
    }

    private resolveTtl(ttl: number | undefined): number | null {
        if (ttl === undefined)
            return this.defaultTtlMs;
        if (typeof ttl !== "number" || !Number.isFinite(ttl) || !Number.isInteger(ttl) || ttl < 0)
            throw new RpcError(McpError.invalidParams, "task.ttl must be a non-negative integer");
        return Math.min(ttl, this.maxTtlMs);
    }

    private snapshot(task: McpTask): McpTask {
        return { ...task };
    }
}
