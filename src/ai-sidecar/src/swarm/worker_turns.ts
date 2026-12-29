import { ErrorCode, Method, type SwarmTurnParams, type SwarmTurnResult } from "../protocol";
import { isObject, RpcError } from "../rpc";
import type { WorkerTurnContext, WorkerTurnResult, WorkerTurnRunner } from "./types";

type Request = (method: string, params: unknown) => Promise<unknown>;

const kStopsSwarm = new Set(["cost_cap", "daily_cap", "declined", "stopped"]);

const kStopReasons: Record<string, string> = {
    cap: "The thread's cost cap stopped the swarm.",
    dailyCap: "Today's AI cost cap stopped the swarm.",
    parent: "The user stopped the swarm.",
};

function refusalStop(error: unknown): WorkerTurnResult | undefined {
    if (!(error instanceof RpcError) || error.code !== ErrorCode.taskRefused || !isObject(error.data))
        return undefined;
    return kStopsSwarm.has(String(error.data.code)) ? { stopped: { all: true, reason: error.message } } : undefined;
}

function outcome(result: SwarmTurnResult): WorkerTurnResult {
    const spent = { usage: result.usage, costUsd: result.costUsd };
    switch (result.status) {
    case "done":
        return { ...spent, replyText: result.text || "Finished without a report." };
    case "stopped": {
        const reason = kStopReasons[result.stoppedFor];
        return { ...spent, stopped: { all: reason !== undefined, reason: reason ?? "" } };
    }
    default:
        return { ...spent, failure: result.detail || `The turn ended as ${result.status}.` };
    }
}

async function run(ctx: WorkerTurnContext, request: Request): Promise<WorkerTurnResult> {
    ctx.signal.throwIfAborted();
    const { swarmId, sessionId, fork, worker } = ctx;
    const key = { sessionId, swarmId, worker: worker.name };
    const stop = () => void request(Method.swarmTurnStop, key).catch(() => {});
    ctx.signal.addEventListener("abort", stop, { once: true });
    const params: SwarmTurnParams = { ...key, prompt: ctx.takePrompt(), queued: ctx.queued(), role: worker.role, model: worker.model, mode: worker.mode,
        scope: worker.scope, ...(fork ? { fork } : {}) };
    try {
        return outcome(await request(Method.swarmTurn, params) as SwarmTurnResult);
    } catch (error) {
        ctx.returnPrompt();
        const stopped = refusalStop(error);
        if (stopped)
            return stopped;
        throw error;
    } finally {
        ctx.signal.removeEventListener("abort", stop);
    }
}

/** Runs each worker's turns in the app, one at a time: a stopped turn has ended there before the next one starts. */
export function appWorkerTurns(request: Request): WorkerTurnRunner {
    const last = new Map<string, Promise<unknown>>();
    return (ctx) => {
        const key = JSON.stringify([ctx.swarmId, ctx.worker.name]);
        const turn = (last.get(key) ?? Promise.resolve()).then(() => run(ctx, request));
        const settled = turn.catch(() => {}).then(() => {
            if (last.get(key) === settled)
                last.delete(key);
        });
        last.set(key, settled);
        return turn;
    };
}
