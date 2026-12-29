import type { AgentModeId, SessionModel } from "../protocol";
import type { Tool } from "../tools/catalogue";
import type { CallToolResult, ToolSource } from "../tools/toolset";
import type { PlanUpdatePatch } from "./board";
import type { AddWorkerSpec, SwarmRuntime } from "./runtime";
import type {
    LineFieldName,
    SwarmGoal,
    SwarmGroup,
    SwarmScope,
    SwarmTaskItem,
    SwarmTaskStatus,
} from "./types";

const kLineFields: readonly LineFieldName[] = [
    "text",
    "translation",
    "style",
    "start",
    "end",
    "tags",
    "layer",
    "actor",
    "effect",
    "comment",
    "margins",
    "unconfirmed",
];

const kTaskStatuses: readonly SwarmTaskStatus[] = [
    "pending",
    "in_progress",
    "done",
    "blocked",
    "failed",
];

const kModes: readonly AgentModeId[] = ["manual", "auto", "full"];

const kModelSchema = {
    type: "object",
    description: "A target as agent_capabilities lists it: a providerId and a model, or an agent.",
    properties: {
        providerId: { type: "string", minLength: 1 },
        model: { type: "string", minLength: 1 },
        agent: { type: "string", minLength: 1 },
    },
    additionalProperties: false,
};

const kScopeSchema = {
    type: "object",
    description: "Typed ownership lease for this worker: lineField, signBlock, honyaFiles, readOnly, or muxOutput.",
    properties: {
        kind: { type: "string", enum: ["lineField", "signBlock", "honyaFiles", "readOnly", "muxOutput"] },
        document: { type: "integer", minimum: 1 },
        lines: { type: "array", items: { type: "integer", minimum: 1 } },
        lineRange: {
            type: "array",
            items: { type: "integer", minimum: 1 },
            minItems: 2,
            maxItems: 2,
        },
        fields: { type: "array", items: { type: "string", enum: [...kLineFields] } },
        blocks: { type: "array", items: { type: "string" } },
        allowedStyles: { type: "array", items: { type: "string" } },
        timeRange: {
            type: "array",
            items: { type: "integer" },
            minItems: 2,
            maxItems: 2,
        },
        mayInsert: { type: "boolean" },
        mayEditOwnLines: { type: "boolean" },
        projectDir: { type: "string" },
        allowedPaths: { type: "array", items: { type: "string" } },
        outputPaths: { type: "array", items: { type: "string" } },
    },
    required: ["kind"],
    additionalProperties: false,
};

function tool(
    name: string,
    description: string,
    properties: Record<string, unknown>,
    required: string[],
    annotations: { readOnlyHint: boolean; destructiveHint: boolean; idempotentHint: boolean },
): Tool {
    return {
        name,
        description,
        inputSchema: { type: "object", properties, required, additionalProperties: false },
        annotations: { ...annotations, openWorldHint: false },
        _meta: { "hikari/group": "swarm" },
    } as Tool;
}

export const kSwarmTools: Tool[] = [
    tool(
        "swarm_title",
        "Names the active swarm and optionally sets its headline goal.",
        {
            title: { type: "string", minLength: 1, maxLength: 120 },
            goal: {
                type: "object",
                properties: {
                    title: { type: "string", minLength: 1 },
                    line: { type: "string" },
                },
                required: ["title", "line"],
                additionalProperties: false,
            },
        },
        ["title"],
        { readOnlyHint: false, destructiveHint: false, idempotentHint: true },
    ),
    tool(
        "swarm_add",
        "Spawns a specialist worker (or sharded <name>-1..k via n or tasks) with a typed SwarmScope lease and posts its brief to the shared board. Workers run in the background: end your turn, and what they post arrives as a message when they mention you or all of them wait. Don't poll.",
        {
            name: { type: "string", minLength: 1, maxLength: 24 },
            role: { type: "string", maxLength: 80 },
            brief: { type: "string", minLength: 1 },
            model: kModelSchema,
            mode: { type: "string", enum: [...kModes] },
            scope: kScopeSchema,
            scopes: { type: "array", items: kScopeSchema, minItems: 1, maxItems: 32 },
            channels: { type: "array", items: { type: "string" } },
            fork: { type: "string" },
            n: { type: "integer", minimum: 1, maximum: 32 },
            tasks: { type: "array", items: { type: "string", minLength: 1 }, minItems: 1, maxItems: 32 },
            currentTask: { type: "string" },
            wake: { type: "boolean" },
        },
        ["name", "brief"],
        { readOnlyHint: false, destructiveHint: false, idempotentHint: false },
    ),
    tool(
        "swarm_status",
        "Returns the swarm's goal, work matrix, budget, worker roster, and optional unread #seq board messages.",
        {
            since: { type: "integer", minimum: 0 },
            channel: { type: "string" },
        },
        [],
        { readOnlyHint: true, destructiveHint: false, idempotentHint: true },
    ),
    tool(
        "swarm_post",
        "Posts a #seq message to a swarm board channel, waking any @mentioned sleeping or stopped workers.",
        {
            body: { type: "string", minLength: 1 },
            channel: { type: "string" },
            to: { type: "array", items: { type: "string" } },
        },
        ["body"],
        { readOnlyHint: false, destructiveHint: false, idempotentHint: false },
    ),
    tool(
        "swarm_model",
        "Switches a waiting or stopped worker (or group, all, or coordinator) to a new model while preserving full conversation history.",
        {
            target: { type: "string", minLength: 1 },
            model: kModelSchema,
            reason: { type: "string" },
            resume: { type: "boolean" },
        },
        ["target", "model"],
        { readOnlyHint: false, destructiveHint: false, idempotentHint: false },
    ),
    tool(
        "swarm_kill",
        "Permanently terminates a swarm worker and cancels any active turn.",
        {
            worker: { type: "string", minLength: 1 },
            reason: { type: "string" },
        },
        ["worker"],
        { readOnlyHint: false, destructiveHint: true, idempotentHint: true },
    ),
    tool(
        "swarm_plan_update",
        "Updates the swarm's plan.json work-item matrix (goal, outcome groups, and tasks with status and owner).",
        {
            goal: {
                type: "object",
                properties: {
                    title: { type: "string", minLength: 1 },
                    line: { type: "string" },
                },
                required: ["title", "line"],
                additionalProperties: false,
            },
            groups: {
                type: "array",
                items: {
                    type: "object",
                    properties: {
                        id: { type: "string", minLength: 1 },
                        title: { type: "string", minLength: 1 },
                        status: { type: "string", enum: [...kTaskStatuses] },
                        taskIds: { type: "array", items: { type: "string" } },
                    },
                    required: ["id", "title", "status", "taskIds"],
                    additionalProperties: false,
                },
            },
            tasks: {
                type: "array",
                items: {
                    type: "object",
                    properties: {
                        id: { type: "string", minLength: 1 },
                        title: { type: "string", minLength: 1 },
                        status: { type: "string", enum: [...kTaskStatuses] },
                        owner: { type: "string" },
                        groupId: { type: "string" },
                        note: { type: "string" },
                    },
                    required: ["id", "title", "status"],
                    additionalProperties: false,
                },
            },
        },
        [],
        { readOnlyHint: false, destructiveHint: false, idempotentHint: true },
    ),
];

function isObject(value: unknown): value is Record<string, unknown> {
    return typeof value === "object" && value !== null && !Array.isArray(value);
}

function ok(value: Record<string, unknown>): CallToolResult {
    return {
        content: [{ type: "text", text: JSON.stringify(value) }],
        structuredContent: value,
    };
}

function fail(message: string): CallToolResult {
    return { content: [{ type: "text", text: message }], isError: true };
}

function parseModel(value: unknown): SessionModel {
    if (isObject(value) && typeof value.agent === "string" && value.agent)
        return { providerId: `agent:${value.agent}`, model: typeof value.model === "string" ? value.model : "" };
    if (!isObject(value) || typeof value.providerId !== "string" || typeof value.model !== "string"
        || !value.providerId || !value.model) {
        throw new Error("model needs a providerId and a model, or an agent.");
    }
    return { providerId: value.providerId, model: value.model };
}

function parsePositiveIntArray(value: unknown, label: string): number[] {
    if (!Array.isArray(value) || value.length === 0
        || !value.every((n) => typeof n === "number" && Number.isInteger(n) && n >= 1)) {
        throw new Error(`${label} must be a non-empty array of positive integers.`);
    }
    return value as number[];
}

function parseNonEmptyStringArray(value: unknown, label: string): string[] {
    if (!Array.isArray(value) || value.length === 0
        || !value.every((s) => typeof s === "string" && s.trim().length > 0)) {
        throw new Error(`${label} must be a non-empty array of non-empty strings.`);
    }
    return (value as string[]).map((s) => s.trim());
}

function parseScope(value: unknown): SwarmScope {
    if (!isObject(value) || typeof value.kind !== "string")
        throw new Error("scope must be an object with a kind.");
    switch (value.kind) {
    case "readOnly":
        return { kind: "readOnly" };
    case "lineField": {
        if (typeof value.document !== "number" || !Number.isInteger(value.document) || value.document < 1)
            throw new Error("lineField scope requires a positive integer document.");
        if (!Array.isArray(value.fields) || value.fields.length === 0
            || !value.fields.every((f) => typeof f === "string" && (kLineFields as readonly string[]).includes(f))) {
            throw new Error(`lineField scope requires fields from: ${kLineFields.join(", ")}.`);
        }
        const out: SwarmScope = {
            kind: "lineField",
            document: value.document,
            fields: value.fields as LineFieldName[],
        };
        if (value.lines !== undefined)
            out.lines = parsePositiveIntArray(value.lines, "lineField.lines");
        if (value.lineRange !== undefined) {
            if (!Array.isArray(value.lineRange) || value.lineRange.length !== 2
                || !value.lineRange.every((l) => typeof l === "number" && Number.isInteger(l) && l >= 1)
                || (value.lineRange[0] as number) > (value.lineRange[1] as number)) {
                throw new Error("lineField.lineRange must be [start, end] of positive integers with start <= end.");
            }
            out.lineRange = [value.lineRange[0] as number, value.lineRange[1] as number];
        }
        return out;
    }
    case "signBlock": {
        if (typeof value.document !== "number" || !Number.isInteger(value.document) || value.document < 1)
            throw new Error("signBlock scope requires a positive integer document.");
        const out: Extract<SwarmScope, { kind: "signBlock" }> = {
            kind: "signBlock",
            document: value.document,
        };
        if (value.blocks !== undefined)
            out.blocks = parseNonEmptyStringArray(value.blocks, "signBlock.blocks");
        if (value.allowedStyles !== undefined)
            out.allowedStyles = parseNonEmptyStringArray(value.allowedStyles, "signBlock.allowedStyles");
        if (value.timeRange !== undefined) {
            if (!Array.isArray(value.timeRange) || value.timeRange.length !== 2
                || !value.timeRange.every((t) => typeof t === "number" && Number.isInteger(t))
                || (value.timeRange[0] as number) >= (value.timeRange[1] as number)) {
                throw new Error("signBlock.timeRange must be [startMs, endMs] integers with startMs < endMs.");
            }
            out.timeRange = [value.timeRange[0] as number, value.timeRange[1] as number];
        }
        if (value.mayInsert !== undefined) {
            if (typeof value.mayInsert !== "boolean")
                throw new Error("signBlock.mayInsert must be a boolean.");
            out.mayInsert = value.mayInsert;
        }
        if (value.mayEditOwnLines !== undefined) {
            if (typeof value.mayEditOwnLines !== "boolean")
                throw new Error("signBlock.mayEditOwnLines must be a boolean.");
            out.mayEditOwnLines = value.mayEditOwnLines;
        }
        return out;
    }
    case "honyaFiles": {
        if (typeof value.projectDir !== "string" || !value.projectDir.trim())
            throw new Error("honyaFiles scope requires a non-empty projectDir.");
        const out: Extract<SwarmScope, { kind: "honyaFiles" }> = {
            kind: "honyaFiles",
            projectDir: value.projectDir,
        };
        if (value.allowedPaths !== undefined)
            out.allowedPaths = parseNonEmptyStringArray(value.allowedPaths, "honyaFiles.allowedPaths");
        return out;
    }
    case "muxOutput": {
        return {
            kind: "muxOutput",
            outputPaths: parseNonEmptyStringArray(value.outputPaths, "muxOutput.outputPaths"),
        };
    }
    default:
        throw new Error(`Unknown SwarmScope kind "${value.kind}".`);
    }
}

function parseGoal(value: unknown): SwarmGoal {
    if (!isObject(value) || typeof value.title !== "string" || typeof value.line !== "string")
        throw new Error("goal must have title and line strings.");
    return { title: value.title, line: value.line };
}

function parseMode(value: unknown): AgentModeId {
    const mode = kModes.find((m) => m === value);
    if (!mode)
        throw new Error(`mode must be one of: ${kModes.join(", ")}.`);
    return mode;
}

function parseWorkItem(value: unknown, label: string): { id: string; title: string; status: SwarmTaskStatus } {
    if (!isObject(value) || typeof value.id !== "string" || !value.id || typeof value.title !== "string" || !value.title)
        throw new Error(`Each ${label} needs non-empty id and title strings.`);
    const status = kTaskStatuses.find((s) => s === value.status);
    if (!status)
        throw new Error(`${label} "${value.id}" needs a status from: ${kTaskStatuses.join(", ")}.`);
    return { id: value.id, title: value.title, status };
}

function parseGroup(value: unknown): SwarmGroup {
    const item = parseWorkItem(value, "group");
    const { taskIds } = value as Record<string, unknown>;
    if (!Array.isArray(taskIds) || !taskIds.every((id) => typeof id === "string"))
        throw new Error(`group "${item.id}" needs taskIds, an array of task ids.`);
    return { ...item, taskIds: taskIds as string[] };
}

function parseTask(value: unknown): SwarmTaskItem {
    const task: SwarmTaskItem = parseWorkItem(value, "task");
    for (const key of ["owner", "groupId", "note"] as const) {
        const text = (value as Record<string, unknown>)[key];
        if (text === undefined || text === null)
            continue;
        if (typeof text !== "string")
            throw new Error(`task "${task.id}": ${key} must be a string.`);
        task[key] = text;
    }
    return task;
}

function parseList<T>(value: unknown, label: string, parse: (item: unknown) => T): T[] {
    if (!Array.isArray(value))
        throw new Error(`${label} must be an array.`);
    return value.map((item) => parse(item));
}

/** Sidecar-native coordinator & worker tools for `$swarm` orchestration. */
export type SwarmUse = "read" | "change" | "create";

const kUses: Record<string, SwarmUse> = {
    swarm_add: "create",
    swarm_title: "create",
    swarm_plan_update: "create",
    swarm_post: "change",
    swarm_model: "change",
};

export class SwarmTools implements ToolSource {
    readonly group = "swarm";
    readonly description = "Swarm orchestration: shared #seq board, specialist workers, live model switching, and plan matrix.";

    constructor(
        private readonly resolveRuntime: (use: SwarmUse) => SwarmRuntime,
        private readonly callerName = "coordinator",
        private readonly isOffered: () => boolean = () => false,
    ) {}

    get offered(): boolean {
        return this.isOffered();
    }

    tools(): Tool[] {
        return kSwarmTools;
    }

    async call(name: string, args: Record<string, unknown>): Promise<CallToolResult> {
        try {
            const swarm = this.resolveRuntime(kUses[name] ?? "read");
            switch (name) {
            case "swarm_title": {
                if (typeof args.title !== "string")
                    return fail("swarm_title requires a title string.");
                const goal = args.goal !== undefined ? parseGoal(args.goal) : undefined;
                const result = swarm.setTitle(args.title, goal, this.callerName);
                return ok({ swarmId: swarm.swarmId, ...result });
            }
            case "swarm_add": {
                if (typeof args.name !== "string" || typeof args.brief !== "string")
                    return fail("swarm_add requires name and brief.");
                let scopes: SwarmScope[] | undefined;
                if (args.scopes !== undefined) {
                    if (!Array.isArray(args.scopes) || args.scopes.length === 0)
                        return fail("swarm_add: scopes must be a non-empty array of SwarmScope objects.");
                    scopes = args.scopes.map((s) => parseScope(s));
                }
                const spec: AddWorkerSpec = {
                    name: args.name,
                    brief: args.brief,
                    ...(typeof args.role === "string" ? { role: args.role } : {}),
                    ...(args.model !== undefined ? { model: parseModel(args.model) } : {}),
                    ...(args.mode != null ? { mode: parseMode(args.mode) } : {}),
                    ...(args.scope !== undefined ? { scope: parseScope(args.scope) } : {}),
                    ...(scopes !== undefined ? { scopes } : {}),
                    ...(Array.isArray(args.channels) ? { channels: args.channels.map(String) } : {}),
                    ...(typeof args.fork === "string" ? { fork: args.fork } : {}),
                    ...(typeof args.n === "number" ? { n: args.n } : {}),
                    ...(Array.isArray(args.tasks) ? { tasks: args.tasks.map(String) } : {}),
                    ...(typeof args.currentTask === "string" ? { currentTask: args.currentTask } : {}),
                    ...(typeof args.wake === "boolean" ? { wake: args.wake } : {}),
                };
                const workers = swarm.addWorkers(spec, this.callerName);
                return ok({ swarmId: swarm.swarmId, workers });
            }
            case "swarm_status": {
                const snap = swarm.snapshot();
                const since = typeof args.since === "number" ? args.since : undefined;
                const channel = typeof args.channel === "string" ? args.channel : undefined;
                const messages = since !== undefined || channel !== undefined
                    ? swarm.board.read({ since, channel })
                    : snap.board.slice(-20);
                if (this.callerName === "coordinator")
                    swarm.coordinatorRead(messages);
                return ok({
                    swarmId: snap.swarmId,
                    title: snap.title,
                    state: snap.state,
                    coordinatorModel: snap.coordinatorModel,
                    coordinatorMode: snap.coordinatorMode,
                    maxActiveWorkers: snap.maxActiveWorkers,
                    ...(snap.plan ? { plan: snap.plan } : {}),
                    workers: snap.workers,
                    boardHeadSeq: snap.boardHeadSeq,
                    messages,
                    qaTimeline: snap.qaTimeline,
                    honyaBible: snap.honyaBible,
                    ...(snap.honya ? { honya: snap.honya } : {}),
                    budget: snap.budget,
                });
            }
            case "swarm_post": {
                if (typeof args.body !== "string")
                    return fail("swarm_post requires a body string.");
                if (args.from !== undefined && args.from !== this.callerName)
                    return fail(`Cannot spoof sender "${String(args.from)}" as "${this.callerName}".`);
                const message = swarm.post({
                    from: this.callerName,
                    channel: typeof args.channel === "string" ? args.channel : undefined,
                    to: Array.isArray(args.to) ? args.to.map(String) : undefined,
                    body: args.body,
                });
                return ok({ swarmId: swarm.swarmId, message });
            }
            case "swarm_model": {
                if (typeof args.target !== "string")
                    return fail("swarm_model requires target and model.");
                const result = swarm.switchModel({
                    target: args.target,
                    model: parseModel(args.model),
                    reason: typeof args.reason === "string" ? args.reason : undefined,
                    resume: typeof args.resume === "boolean" ? args.resume : undefined,
                }, this.callerName);
                return ok({ swarmId: swarm.swarmId, ...result });
            }
            case "swarm_kill": {
                if (typeof args.worker !== "string")
                    return fail("swarm_kill requires worker.");
                const worker = swarm.killWorker(
                    args.worker,
                    typeof args.reason === "string" ? args.reason : undefined,
                    this.callerName,
                );
                return ok({ swarmId: swarm.swarmId, worker });
            }
            case "swarm_plan_update": {
                const patch: PlanUpdatePatch = {};
                if (args.goal !== undefined)
                    patch.goal = parseGoal(args.goal);
                if (args.groups != null)
                    patch.groups = parseList(args.groups, "groups", parseGroup);
                if (args.tasks != null)
                    patch.tasks = parseList(args.tasks, "tasks", parseTask);
                const plan = swarm.updatePlan(patch);
                return ok({ swarmId: swarm.swarmId, plan });
            }
            default:
                return fail(`No swarm tool is named "${name}".`);
            }
        } catch (error) {
            return fail(error instanceof Error ? error.message : String(error));
        }
    }
}
