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

const kModelSchema = {
    type: "object",
    properties: {
        providerId: { type: "string", minLength: 1 },
        model: { type: "string", minLength: 1 },
    },
    required: ["providerId", "model"],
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
        "Spawns a specialist worker (or sharded <name>-1..k via n or tasks) with a typed SwarmScope lease and posts its brief to the shared board.",
        {
            name: { type: "string", minLength: 1, maxLength: 24 },
            role: { type: "string", maxLength: 80 },
            brief: { type: "string", minLength: 1 },
            model: kModelSchema,
            mode: { type: "string", enum: ["manual", "auto", "full"] },
            scope: kScopeSchema,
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
            from: { type: "string" },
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
    if (!isObject(value) || typeof value.providerId !== "string" || typeof value.model !== "string"
        || !value.providerId || !value.model) {
        throw new Error("model must have non-empty providerId and model strings.");
    }
    return { providerId: value.providerId, model: value.model };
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
        if (Array.isArray(value.lines) && value.lines.every((l) => typeof l === "number" && Number.isInteger(l)))
            out.lines = value.lines as number[];
        if (Array.isArray(value.lineRange) && value.lineRange.length === 2
            && value.lineRange.every((l) => typeof l === "number" && Number.isInteger(l))) {
            out.lineRange = [value.lineRange[0] as number, value.lineRange[1] as number];
        }
        return out;
    }
    case "signBlock": {
        if (typeof value.document !== "number" || !Number.isInteger(value.document) || value.document < 1)
            throw new Error("signBlock scope requires a positive integer document.");
        return {
            kind: "signBlock",
            document: value.document,
            ...(Array.isArray(value.blocks) ? { blocks: value.blocks.map(String) } : {}),
            ...(Array.isArray(value.allowedStyles) ? { allowedStyles: value.allowedStyles.map(String) } : {}),
            ...(Array.isArray(value.timeRange) && value.timeRange.length === 2
                ? { timeRange: [Number(value.timeRange[0]), Number(value.timeRange[1])] as [number, number] }
                : {}),
            ...(typeof value.mayInsert === "boolean" ? { mayInsert: value.mayInsert } : {}),
            ...(typeof value.mayEditOwnLines === "boolean" ? { mayEditOwnLines: value.mayEditOwnLines } : {}),
        };
    }
    case "honyaFiles": {
        if (typeof value.projectDir !== "string" || !value.projectDir)
            throw new Error("honyaFiles scope requires a non-empty projectDir.");
        return {
            kind: "honyaFiles",
            projectDir: value.projectDir,
            ...(Array.isArray(value.allowedPaths) ? { allowedPaths: value.allowedPaths.map(String) } : {}),
        };
    }
    case "muxOutput": {
        if (!Array.isArray(value.outputPaths) || value.outputPaths.length === 0
            || !value.outputPaths.every((p) => typeof p === "string" && p.length > 0)) {
            throw new Error("muxOutput scope requires non-empty outputPaths.");
        }
        return { kind: "muxOutput", outputPaths: value.outputPaths as string[] };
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

/** Sidecar-native coordinator & worker tools for `$swarm` orchestration. */
export class SwarmTools implements ToolSource {
    readonly group = "swarm";
    readonly description = "Swarm orchestration: shared #seq board, specialist workers, live model switching, and plan matrix.";
    readonly offered: boolean;

    constructor(
        private readonly resolveRuntime: () => SwarmRuntime,
        private readonly callerName = "coordinator",
        offered = false,
    ) {
        this.offered = offered;
    }

    tools(): Tool[] {
        return kSwarmTools;
    }

    async call(name: string, args: Record<string, unknown>): Promise<CallToolResult> {
        try {
            const swarm = this.resolveRuntime();
            switch (name) {
            case "swarm_title": {
                if (typeof args.title !== "string")
                    return fail("swarm_title requires a title string.");
                const goal = args.goal !== undefined ? parseGoal(args.goal) : undefined;
                const result = swarm.setTitle(args.title, goal);
                return ok({ swarmId: swarm.swarmId, ...result });
            }
            case "swarm_add": {
                if (typeof args.name !== "string" || typeof args.brief !== "string")
                    return fail("swarm_add requires name and brief.");
                const spec: AddWorkerSpec = {
                    name: args.name,
                    brief: args.brief,
                    ...(typeof args.role === "string" ? { role: args.role } : {}),
                    ...(args.model !== undefined ? { model: parseModel(args.model) } : {}),
                    ...(typeof args.mode === "string" ? { mode: args.mode as AgentModeId } : {}),
                    ...(args.scope !== undefined ? { scope: parseScope(args.scope) } : {}),
                    ...(Array.isArray(args.channels) ? { channels: args.channels.map(String) } : {}),
                    ...(typeof args.fork === "string" ? { fork: args.fork } : {}),
                    ...(typeof args.n === "number" ? { n: args.n } : {}),
                    ...(Array.isArray(args.tasks) ? { tasks: args.tasks.map(String) } : {}),
                    ...(typeof args.currentTask === "string" ? { currentTask: args.currentTask } : {}),
                    ...(typeof args.wake === "boolean" ? { wake: args.wake } : {}),
                };
                const workers = swarm.addWorkers(spec);
                return ok({ swarmId: swarm.swarmId, workers });
            }
            case "swarm_status": {
                const snap = swarm.snapshot();
                const since = typeof args.since === "number" ? args.since : undefined;
                const channel = typeof args.channel === "string" ? args.channel : undefined;
                const messages = since !== undefined || channel !== undefined
                    ? swarm.board.read({ since, channel })
                    : snap.board.slice(-20);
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
                    budget: snap.budget,
                });
            }
            case "swarm_post": {
                if (typeof args.body !== "string")
                    return fail("swarm_post requires a body string.");
                const message = swarm.post({
                    from: typeof args.from === "string" && args.from.trim() ? args.from.trim() : this.callerName,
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
                });
                return ok({ swarmId: swarm.swarmId, ...result });
            }
            case "swarm_kill": {
                if (typeof args.worker !== "string")
                    return fail("swarm_kill requires worker.");
                const worker = swarm.killWorker(args.worker, typeof args.reason === "string" ? args.reason : undefined);
                return ok({ swarmId: swarm.swarmId, worker });
            }
            case "swarm_plan_update": {
                const patch: PlanUpdatePatch = {};
                if (args.goal !== undefined)
                    patch.goal = parseGoal(args.goal);
                if (Array.isArray(args.groups))
                    patch.groups = args.groups as SwarmGroup[];
                if (Array.isArray(args.tasks))
                    patch.tasks = args.tasks as SwarmTaskItem[];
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
