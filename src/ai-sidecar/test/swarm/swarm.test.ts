import { describe, expect, test } from "bun:test";
import { McpServer } from "../../src/mcp/server";
import { Method } from "../../src/protocol";
import { Peer } from "../../src/rpc";
import { Sidecar } from "../../src/sidecar";
import {
    SwarmRuntime,
    SwarmTools,
    type SwarmClock,
    type SwarmEvent,
    type SwarmTimerHandle,
    type WorkerTurnContext,
    type WorkerTurnResult,
} from "../../src/swarm";

class VirtualClock implements SwarmClock {
    private currentMs = 1_000_000;
    private nextId = 1;
    private readonly timers = new Map<number, { dueMs: number; fn: () => void }>();

    now(): number {
        return this.currentMs;
    }

    schedule(fn: () => void, ms: number): SwarmTimerHandle {
        const id = this.nextId++;
        this.timers.set(id, { dueMs: this.currentMs + ms, fn });
        return {
            cancel: () => {
                this.timers.delete(id);
            },
        };
    }

    advance(ms: number): void {
        const target = this.currentMs + ms;
        while (true) {
            let earliestId: number | undefined;
            let earliestDue = target + 1;
            for (const [id, entry] of this.timers) {
                if (entry.dueMs <= target && entry.dueMs < earliestDue) {
                    earliestDue = entry.dueMs;
                    earliestId = id;
                }
            }
            if (earliestId === undefined)
                break;
            const entry = this.timers.get(earliestId)!;
            this.timers.delete(earliestId);
            this.currentMs = entry.dueMs;
            entry.fn();
        }
        this.currentMs = target;
    }
}

function deferred<T>() {
    let resolve!: (value: T) => void;
    let reject!: (reason?: unknown) => void;
    const promise = new Promise<T>((res, rej) => {
        resolve = res;
        reject = rej;
    });
    return { promise, resolve, reject };
}

describe("$swarm runtime", () => {
    test("sleeping waiting workers consume zero turns until @mentioned and respect concurrency cap", async () => {
        const clock = new VirtualClock();
        const turnsByWorker = new Map<string, number>();
        const started: string[] = [];
        const gates = new Map<string, ReturnType<typeof deferred<WorkerTurnResult>>>();
        const ts1Started = deferred<void>();

        const swarm = new SwarmRuntime({
            sessionId: "sess-1",
            coordinatorModel: { providerId: "anthropic", model: "claude-sonnet-4-6" },
            coordinatorMode: "auto",
            maxActiveWorkers: 2,
            clock,
            runWorkerTurn: async (ctx: WorkerTurnContext) => {
                const count = (turnsByWorker.get(ctx.worker.name) ?? 0) + 1;
                turnsByWorker.set(ctx.worker.name, count);
                started.push(ctx.worker.name);
                if (ctx.worker.name === "ts-1")
                    ts1Started.resolve();
                const gate = gates.get(ctx.worker.name);
                if (gate)
                    return gate.promise;
                return { replyText: `done-${ctx.worker.name}-${count}` };
            },
        });

        swarm.addWorkers({
            name: "tl-1",
            role: "translator",
            brief: "Translate act 1",
            scope: { kind: "lineField", document: 1, lineRange: [1, 10], fields: ["text"] },
            wake: false,
        });
        swarm.addWorkers({
            name: "tl-2",
            role: "translator",
            brief: "Translate act 2",
            scope: { kind: "lineField", document: 1, lineRange: [11, 20], fields: ["text"] },
            wake: false,
        });
        swarm.addWorkers({
            name: "ts-1",
            role: "typesetter",
            brief: "Typeset signs",
            scope: { kind: "signBlock", document: 1, allowedStyles: ["Sign"] },
            wake: false,
        });

        swarm.post({ from: "coordinator", channel: "#general", body: "Status note without mentions." });
        await swarm.settle();
        expect(started).toEqual([]);
        expect(swarm.snapshot().workers.every((w) => w.state === "waiting")).toBe(true);

        gates.set("tl-1", deferred());
        gates.set("tl-2", deferred());
        gates.set("ts-1", deferred());

        swarm.post({ from: "coordinator", channel: "#general", body: "@all start your assigned slices" });
        await Promise.resolve();
        expect(started).toEqual(["tl-1", "tl-2"]);
        expect(swarm.snapshot().workers.find((w) => w.name === "ts-1")?.state).toBe("waiting");

        gates.get("tl-1")!.resolve({ replyText: "act 1 complete" });
        await ts1Started.promise;
        expect(started).toEqual(["tl-1", "tl-2", "ts-1"]);

        gates.get("tl-2")!.resolve({ replyText: "act 2 complete" });
        gates.get("ts-1")!.resolve({
            replyText: "Screenshot: hikari://clips/c1 | @04:12.400 L142 Neon sign matched",
        });
        await swarm.settle();

        const snap = swarm.snapshot();
        expect(snap.boardHeadSeq).toBe(5);
        expect(snap.qaTimeline).toHaveLength(1);
        expect(snap.qaTimeline[0]).toMatchObject({
            worker: "ts-1",
            kind: "screenshot",
            uri: "hikari://clips/c1",
            timestampMs: 252_400,
            lineId: 142,
            status: "pending",
        });

        gates.delete("ts-1");
        const qa = swarm.setQaStatus(snap.qaTimeline[0]!.seq, "fix_requested", "Shift 4px up");
        await swarm.settle();
        expect(qa.status).toBe("fix_requested");
        expect(turnsByWorker.get("ts-1")).toBe(2);
        expect(turnsByWorker.get("tl-1")).toBe(1);
        expect(turnsByWorker.get("tl-2")).toBe(1);
    });

    test("swarm_model switches a waiting worker live while preserving full history and rejects working/killed", async () => {
        const seenModels: string[] = [];
        const seenHistoryLengths: number[] = [];
        let holdGate: ReturnType<typeof deferred<WorkerTurnResult>> | undefined;

        const swarm = new SwarmRuntime({
            sessionId: "sess-model",
            coordinatorModel: { providerId: "anthropic", model: "claude-sonnet-4-6" },
            coordinatorMode: "auto",
            runWorkerTurn: async (ctx) => {
                seenModels.push(`${ctx.worker.model.providerId}/${ctx.worker.model.model}`);
                seenHistoryLengths.push(ctx.history.length);
                if (holdGate) {
                    const g = holdGate;
                    holdGate = undefined;
                    return g.promise;
                }
                return { replyText: `replied-on-${ctx.worker.model.model}` };
            },
        });

        swarm.addWorkers({
            name: "tl",
            role: "translator",
            brief: "Translate dialogue lines",
            model: { providerId: "anthropic", model: "claude-sonnet-4-6" },
            scope: { kind: "lineField", document: 1, lines: [1, 2], fields: ["text"] },
        });
        await swarm.settle();

        const historyBeforeSwitch = swarm.workerHistory("tl");
        expect(historyBeforeSwitch.length).toBeGreaterThanOrEqual(2);

        const switched = swarm.switchModel({
            target: "tl",
            model: { providerId: "openai", model: "gpt-6.3-astra" },
            reason: "quota fallback",
        });
        await swarm.settle();

        expect(switched.switched).toEqual(["tl"]);
        expect(seenModels).toEqual([
            "anthropic/claude-sonnet-4-6",
            "openai/gpt-6.3-astra",
        ]);
        expect(seenHistoryLengths[1]!).toBeGreaterThan(seenHistoryLengths[0]!);
        const historyAfterSwitch = swarm.workerHistory("tl");
        expect(historyAfterSwitch.slice(0, historyBeforeSwitch.length)).toEqual([...historyBeforeSwitch]);

        holdGate = deferred();
        swarm.post({ from: "coordinator", body: "@tl keep going" });
        expect(() => swarm.switchModel({
            target: "tl",
            model: { providerId: "gemini", model: "gemini-4-neon" },
        })).toThrow(/currently working/);
        holdGate.resolve({ replyText: "ok" });
        await swarm.settle();

        swarm.killWorker("tl", "done");
        expect(() => swarm.switchModel({
            target: "tl",
            model: { providerId: "gemini", model: "gemini-4-neon" },
        })).toThrow(/No swarm member|killed/);
    });

    test("enforces strict mode ceiling, scope non-overlap, sharding with fork, and budget cap", async () => {
        const events: SwarmEvent[] = [];
        const swarm = new SwarmRuntime({
            sessionId: "sess-guard",
            coordinatorModel: { providerId: "anthropic", model: "claude-sonnet-4-6" },
            coordinatorMode: "manual",
            budget: { maxTokens: 1000, maxCostUsd: 0.5, dailyRemainingUsd: 0.4 },
            onEvent: (e) => events.push(e),
            coordinatorHistory: () => [{ author: "user", parts: [{ type: "text", text: "Episode context" }] }],
            runWorkerTurn: async (ctx) => ({
                replyText: `worked ${ctx.worker.name}`,
                usage: { inputTokens: 400, outputTokens: 250 },
                costUsd: 0.25,
            }),
        });

        expect(() => swarm.addWorkers({
            name: "escalator",
            brief: "Try full access",
            mode: "auto",
        })).toThrow(/Mode escalation denied/);

        const sharded = swarm.addWorkers({
            name: "qc",
            brief: "Verify segments",
            tasks: ["Act 1", "Act 2"],
            fork: "coordinator",
            scope: { kind: "readOnly" },
            wake: false,
        });
        expect(sharded.map((w) => w.name)).toEqual(["qc-1", "qc-2"]);
        expect(swarm.workerHistory("qc-1")).toHaveLength(1);

        swarm.addWorkers({
            name: "tl-a",
            brief: "Translate lines 1-5",
            scope: { kind: "lineField", document: 1, lineRange: [1, 5], fields: ["text"] },
            wake: false,
        });
        expect(() => swarm.addWorkers({
            name: "tl-b",
            brief: "Overlap line 5",
            scope: { kind: "lineField", document: 1, lineRange: [5, 10], fields: ["text"] },
            wake: false,
        })).toThrow(/Scope overlap/);

        swarm.addWorkers({
            name: "ts-a",
            brief: "Style lines 1-5",
            scope: { kind: "lineField", document: 1, lineRange: [1, 5], fields: ["style", "tags"] },
            wake: false,
        });

        swarm.post({ from: "coordinator", body: "@qc-1 @qc-2 run check" });
        await swarm.settle();

        const snap = swarm.snapshot();
        expect(snap.budget.exceeded).toBe(true);
        expect(snap.state).toBe("stopped");
        expect(events.some((e) => e.event === "budget_updated" && e.budget.exceeded)).toBe(true);
        expect(() => swarm.addWorkers({ name: "late", brief: "too late" })).toThrow(/stopped|budget/);
    });

    test("Emergency Stop All cancels active worker turns and active MCP tasks", async () => {
        const abortedWorkers: string[] = [];
        const started = deferred<void>();
        const workerBlocked = deferred<WorkerTurnResult>();

        let mcpTaskAborted = false;
        const mcpServer = new McpServer(
            () => ({ call: () => Promise.reject(new Error("unused")) }),
            { name: "hikarisub", title: "HikariSub", version: "1" },
            undefined,
            () => [{
                group: "test",
                offered: true,
                description: "Long task",
                tools: () => [{
                    name: "slow_job",
                    description: "Waits until aborted",
                    inputSchema: { type: "object", properties: {}, required: [], additionalProperties: false },
                    annotations: { readOnlyHint: false, destructiveHint: false, idempotentHint: false, openWorldHint: false },
                    _meta: { "hikari/group": "test" },
                }],
                call: (_name, _args, ctx) => new Promise((_resolve, reject) => {
                    ctx?.signal.addEventListener("abort", () => {
                        mcpTaskAborted = true;
                        reject(new Error("aborted"));
                    }, { once: true });
                }),
            }],
        );

        const mcpMeta = {
            "io.modelcontextprotocol/protocolVersion": "2026-07-28",
            "io.modelcontextprotocol/clientCapabilities": {},
            "io.modelcontextprotocol/clientInfo": { name: "test", version: "1.0" },
        };
        const taskResp = await mcpServer.message("conn-1", JSON.stringify({
            jsonrpc: "2.0",
            id: 1,
            method: "tools/call",
            params: {
                name: "slow_job",
                arguments: {},
                task: {},
                _meta: mcpMeta,
            },
        }));
        const createdTaskId = JSON.parse(taskResp.reply!).result.task.taskId as string;
        await Promise.resolve();

        const swarm = new SwarmRuntime({
            sessionId: "sess-stop",
            coordinatorModel: { providerId: "anthropic", model: "claude-sonnet-4-6" },
            coordinatorMode: "auto",
            cancelMcpTasks: () => {
                mcpServer.cancelAllTasks();
            },
            runWorkerTurn: async (ctx) => {
                ctx.signal.addEventListener("abort", () => abortedWorkers.push(ctx.worker.name), { once: true });
                started.resolve();
                return workerBlocked.promise;
            },
        });

        swarm.addWorkers({
            name: "worker-1",
            brief: "Long running work",
            scope: { kind: "readOnly" },
        });
        await started.promise;

        swarm.stopAll("User hit Emergency Stop");
        expect(abortedWorkers).toEqual(["worker-1"]);
        expect(mcpTaskAborted).toBe(true);
        expect(swarm.snapshot().state).toBe("stopped");
        expect(swarm.snapshot().workers[0]?.state).toBe("stopped");

        const statusResp = await mcpServer.message("conn-1", JSON.stringify({
            jsonrpc: "2.0",
            id: 2,
            method: "tasks/get",
            params: { taskId: createdTaskId, _meta: mcpMeta },
        }));
        expect(JSON.parse(statusResp.reply!).result.status).toBe("cancelled");
    });

    test("deterministic stall monitor nudges the single stalled member via virtual clock", async () => {
        const clock = new VirtualClock();
        const swarm = new SwarmRuntime({
            sessionId: "sess-monitor",
            coordinatorModel: { providerId: "anthropic", model: "claude-sonnet-4-6" },
            coordinatorMode: "auto",
            clock,
            monitor: { intervalMs: 60_000, stallThresholdMs: 120_000 },
        });

        swarm.setTitle("Episode 04", { title: "Ship Ep 04", line: "Translate and QC" });
        swarm.updatePlan({
            groups: [{ id: "g1", title: "Translation", status: "in_progress", taskIds: ["t1"] }],
            tasks: [{ id: "t1", title: "Translate Act 1", status: "in_progress", owner: "tl-1", groupId: "g1" }],
        });
        swarm.addWorkers({
            name: "tl-1",
            brief: "Translate Act 1",
            scope: { kind: "lineField", document: 1, lineRange: [1, 50], fields: ["text"] },
            wake: false,
        });
        swarm.monitor!.start();

        clock.advance(60_000);
        expect(swarm.board.allMessages()).toHaveLength(0);

        clock.advance(60_000);
        const messages = swarm.board.allMessages();
        expect(messages).toHaveLength(1);
        expect(messages[0]!.from).toBe("monitor");
        expect(messages[0]!.mentions).toEqual(["tl-1"]);

        swarm.markDone("complete");
        clock.advance(240_000);
        expect(swarm.monitor!.running).toBe(false);
    });

    test("SwarmTools and Sidecar emit _hikari/swarm.event and handle _hikari/swarm.command", async () => {
        const sent: { method: string; params: unknown }[] = [];
        let sidecarPeer!: Peer;
        let hostPeer!: Peer;
        const enc = new TextEncoder();
        hostPeer = new Peer((line) => sidecarPeer.feed(enc.encode(line)), () => {});
        sidecarPeer = new Peer((line) => hostPeer.feed(enc.encode(line)), () => {});
        hostPeer.onNotification(Method.swarmEvent, (params) => {
            sent.push({ method: Method.swarmEvent, params });
        });

        const sidecar = new Sidecar(sidecarPeer, {
            buildId: "test",
            hikariApiVersion: 1,
            version: "0.1.0",
            packages: {},
        });
        await hostPeer.request(Method.initialize, { protocolVersion: 1, hikariApiVersion: 1, buildId: "test" });

        const runtime = sidecar.swarms.getOrCreate({
            sessionId: "coord-1",
            coordinatorModel: { providerId: "anthropic", model: "claude-sonnet-4-6" },
            coordinatorMode: "auto",
        });
        const tools = new SwarmTools(() => runtime, "coordinator", true);

        const titleRes = await tools.call("swarm_title", {
            title: "Ep 04 Swarm",
            goal: { title: "Complete Ep 04", line: "TL + TS + QC" },
        });
        expect(titleRes.isError).toBeUndefined();

        const planRes = await tools.call("swarm_plan_update", {
            groups: [{ id: "tl", title: "Translation", status: "in_progress", taskIds: ["act1"] }],
            tasks: [{ id: "act1", title: "Translate Act 1", status: "in_progress", owner: "tl-1", groupId: "tl" }],
        });
        expect(planRes.isError).toBeUndefined();

        const addRes = await tools.call("swarm_add", {
            name: "tl-1",
            brief: "Translate lines 1-20",
            scope: { kind: "lineField", document: 1, lineRange: [1, 20], fields: ["text"] },
            channels: ["#bible"],
        });
        expect(addRes.isError).toBeUndefined();

        const statusRes = await tools.call("swarm_status", {});
        expect(statusRes.structuredContent?.title).toBe("Ep 04 Swarm");
        expect((statusRes.structuredContent?.workers as unknown[]).length).toBe(1);

        const pauseWorkerRes = await hostPeer.request(Method.swarmCommand, {
            swarmId: runtime.swarmId,
            command: { command: "pause_worker", worker: "tl-1", reason: "check glossary" },
        }) as { ok: boolean; worker: { state: string } };
        expect(pauseWorkerRes.ok).toBe(true);
        expect(pauseWorkerRes.worker.state).toBe("paused");

        const resumeWorkerRes = await hostPeer.request(Method.swarmCommand, {
            swarmId: runtime.swarmId,
            command: { command: "resume_worker", worker: "tl-1" },
        }) as { ok: boolean; worker: { state: string } };
        expect(resumeWorkerRes.ok).toBe(true);
        expect(resumeWorkerRes.worker.state).toBe("waiting");

        const cmdRes = await hostPeer.request(Method.swarmCommand, {
            swarmId: runtime.swarmId,
            command: { command: "stop_all", reason: "host stop" },
        }) as { ok: boolean; state: string };
        expect(cmdRes).toEqual({ ok: true, state: "stopped" });

        const snapRes = await hostPeer.request(Method.swarmSnapshot, {
            swarmId: runtime.swarmId,
        }) as { snapshot: { state: string; title: string } };
        expect(snapRes.snapshot.state).toBe("stopped");
        expect(snapRes.snapshot.title).toBe("Ep 04 Swarm");

        expect(sent.some((e) => (e.params as SwarmEvent).event === "title_updated")).toBe(true);
        expect(sent.some((e) => (e.params as SwarmEvent).event === "board_posted")).toBe(true);
        expect(sent.some((e) => (e.params as SwarmEvent).event === "state_changed")).toBe(true);

        await hostPeer.request(Method.sessionClose, { sessionId: "coord-1" });
        expect(sidecar.swarms.forSession("coord-1")).toBe(runtime);
        await hostPeer.request(Method.sessionClose, { sessionId: "coord-1", discard: true });
        expect(sidecar.swarms.forSession("coord-1")).toBeUndefined();
        expect(sidecar.swarms.listSnapshots()).toEqual([]);
    });

    test("worker posting while working does not skip unread mentions queued for pendingWake", async () => {
        const turn1Started = deferred<void>();
        const turn1Gate = deferred<WorkerTurnResult>();
        const deliveredBodies: string[][] = [];
        let turnNum = 0;

        const swarm = new SwarmRuntime({
            sessionId: "sess-unread",
            coordinatorModel: { providerId: "anthropic", model: "claude-sonnet-4-6" },
            coordinatorMode: "auto",
            runWorkerTurn: async (ctx) => {
                turnNum++;
                deliveredBodies.push(ctx.unreadMessages.map((m) => m.body));
                if (turnNum === 1) {
                    turn1Started.resolve();
                    return turn1Gate.promise;
                }
                return { replyText: "handled follow-up" };
            },
        });

        swarm.addWorkers({
            name: "tl-1",
            brief: "Start act 1",
            scope: { kind: "lineField", document: 1, lineRange: [1, 10], fields: ["text"] },
        });
        await turn1Started.promise;

        swarm.post({ from: "coordinator", body: "@tl-1 urgent glossary change" });
        turn1Gate.resolve({ replyText: "finished initial draft" });
        await swarm.settle();

        expect(turnNum).toBe(2);
        expect(deliveredBodies[1]).toEqual(["@tl-1 urgent glossary change"]);
    });

    test("pauseWorker preserves queued mentions across resumeWorker, resumeAll, and stopAll transitions paused workers", async () => {
        const w1Started = deferred<void>();
        const w1Gate = deferred<WorkerTurnResult>();
        const w2Delivered: string[][] = [];

        const swarm = new SwarmRuntime({
            sessionId: "sess-pause-wake",
            coordinatorModel: { providerId: "anthropic", model: "claude-sonnet-4-6" },
            coordinatorMode: "auto",
            maxActiveWorkers: 1,
            runWorkerTurn: async (ctx) => {
                if (ctx.worker.name === "w1") {
                    w1Started.resolve();
                    return w1Gate.promise;
                }
                w2Delivered.push(ctx.unreadMessages.map((m) => m.body));
                return { replyText: "w2 done" };
            },
        });

        swarm.addWorkers({
            name: "w1",
            brief: "Hold slot",
            scope: { kind: "readOnly" },
        });
        await w1Started.promise;

        swarm.addWorkers({
            name: "w2",
            brief: "Queued behind w1",
            scope: { kind: "readOnly" },
        });
        swarm.pauseWorker("w2", "hold");
        w1Gate.resolve({ replyText: "w1 done" });
        await swarm.settle();
        expect(w2Delivered).toHaveLength(0);

        swarm.pauseAll();
        swarm.post({ from: "coordinator", body: "@w2 extra note while paused" });
        swarm.resumeAll();
        await swarm.settle();
        expect(w2Delivered).toHaveLength(0);

        swarm.resumeWorker("w2");
        await swarm.settle();
        expect(w2Delivered).toHaveLength(1);
        expect(w2Delivered[0]?.some((b) => b.includes("Queued behind w1"))).toBe(true);
        expect(w2Delivered[0]?.some((b) => b.includes("extra note while paused"))).toBe(true);

        swarm.pauseWorker("w2", "pause before stop");
        expect(swarm.snapshot().workers.find((w) => w.name === "w2")?.state).toBe("paused");
        swarm.stopAll("emergency");
        expect(swarm.snapshot().workers.find((w) => w.name === "w2")?.state).toBe("stopped");
    });

    test("enforces caller authorization, atomic swarm_model, anti-spoofing, and Sidecar mode ceiling", async () => {
        const events: SwarmEvent[] = [];
        const holdGate = deferred<WorkerTurnResult>();
        const workerStarted = deferred<void>();

        const swarm = new SwarmRuntime({
            sessionId: "sess-auth",
            coordinatorModel: { providerId: "anthropic", model: "claude-sonnet-4-6" },
            coordinatorMode: "auto",
            onEvent: (e) => events.push(e),
            runWorkerTurn: async (ctx) => {
                if (ctx.worker.name === "w-busy") {
                    workerStarted.resolve();
                    return holdGate.promise;
                }
                return { replyText: "ok" };
            },
        });
        expect(events[0]?.event).toBe("snapshot");

        swarm.addWorkers({ name: "w-idle", brief: "Idle worker", mode: "manual", wake: false });
        swarm.addWorkers({ name: "w-busy", brief: "Busy worker", mode: "auto" });
        await workerStarted.promise;

        const idleTools = new SwarmTools(() => swarm, "w-idle", true);
        expect((await idleTools.call("swarm_title", { title: "Hijack" })).isError).toBe(true);
        expect((await idleTools.call("swarm_post", { from: "coordinator", body: "spoof" })).isError).toBe(true);
        expect((await idleTools.call("swarm_kill", { worker: "w-busy" })).isError).toBe(true);
        expect((await idleTools.call("swarm_model", {
            target: "w-busy",
            model: { providerId: "openai", model: "gpt-6.3-astra" },
        })).isError).toBe(true);
        expect((await idleTools.call("swarm_add", {
            name: "helper",
            brief: "escalate",
            mode: "auto",
            wake: false,
        })).isError).toBe(true);

        const helperRes = await idleTools.call("swarm_add", {
            name: "helper",
            brief: "manual helper",
            mode: "manual",
            wake: false,
        });
        expect(helperRes.isError).toBeUndefined();
        expect((await idleTools.call("swarm_kill", { worker: "helper" })).isError).toBeUndefined();

        const beforeModel = swarm.snapshot().workers.find((w) => w.name === "w-idle")!.model;
        expect(() => swarm.switchModel({
            target: "all",
            model: { providerId: "openai", model: "gpt-6.3-astra" },
        })).toThrow(/currently working/);
        expect(swarm.snapshot().workers.find((w) => w.name === "w-idle")!.model).toEqual(beforeModel);

        const coordSwitch = swarm.switchModel({
            target: "coordinator",
            model: { providerId: "openai", model: "gpt-6.3-astra" },
        });
        expect(coordSwitch.switched).toEqual(["coordinator"]);
        expect(events.some((e) => e.event === "snapshot" && e.snapshot.coordinatorModel.model === "gpt-6.3-astra")).toBe(true);

        holdGate.resolve({ replyText: "done" });
        await swarm.settle();

        let sidecarPeer!: Peer;
        let hostPeer!: Peer;
        const enc = new TextEncoder();
        hostPeer = new Peer((line) => sidecarPeer.feed(enc.encode(line)), () => {});
        sidecarPeer = new Peer((line) => hostPeer.feed(enc.encode(line)), () => {});
        new Sidecar(sidecarPeer, {
            buildId: "test",
            hikariApiVersion: 1,
            version: "0.1.0",
            packages: {},
        }, undefined, { runWorkerTurn: async () => ({}) });
        await hostPeer.request(Method.initialize, { protocolVersion: 1, hikariApiVersion: 1, buildId: "test" });
        await hostPeer.request(Method.sessionNew, {
            sessionId: "manual-sess",
            model: { providerId: "anthropic", model: "claude-sonnet-4-6" },
            delegate: true,
            mode: "manual",
        });
        const answer = await hostPeer.request(Method.mcpMessage, {
            connection: "channel:manual-sess",
            text: JSON.stringify({ jsonrpc: "2.0", id: 1, method: "tools/call", params: {
                name: "swarm_add",
                arguments: { name: "bad", brief: "escalate", mode: "auto", wake: false },
            } }),
        }) as { reply: string };
        const refused = JSON.parse(answer.reply).result;
        expect(refused.isError).toBe(true);
        expect(refused.content[0].text).toContain("Mode escalation denied");
    });

    test("fails closed on malformed scopes, sharded writable self-overlap, @all echo, paused wakes, timestamps, and multi-artifact QA", async () => {
        const woken: string[] = [];
        const swarm = new SwarmRuntime({
            sessionId: "sess-hardening",
            coordinatorModel: { providerId: "anthropic", model: "claude-sonnet-4-6" },
            coordinatorMode: "auto",
            runWorkerTurn: async (ctx) => {
                woken.push(ctx.worker.name);
                return { replyText: ctx.worker.name === "w1" ? "@all echo attempt @04:12.400 user@example.com" : "ok" };
            },
        });
        const tools = new SwarmTools(() => swarm, "coordinator", true);

        expect((await tools.call("swarm_add", {
            name: "bad-range",
            brief: "malformed",
            scope: { kind: "lineField", document: 1, lineRange: [10, 5], fields: ["text"] },
            wake: false,
        })).isError).toBe(true);
        expect((await tools.call("swarm_add", {
            name: "bad-lines",
            brief: "malformed",
            scope: { kind: "lineField", document: 1, lines: ["not-a-num"], fields: ["text"] },
            wake: false,
        })).isError).toBe(true);
        expect((await tools.call("swarm_add", {
            name: "bad-shard",
            brief: "shared writable",
            n: 2,
            scope: { kind: "lineField", document: 1, lineRange: [1, 10], fields: ["text"] },
            wake: false,
        })).isError).toBe(true);

        expect((await tools.call("swarm_add", { name: "bad-mode", brief: "unknown mode", mode: "root", wake: false })).isError)
            .toBe(true);
        for (const plan of [
            { tasks: [{ id: "t1", title: "Act 1", status: "completed" }] },
            { tasks: [{ id: "t1", status: "done" }] },
            { groups: [{ id: "g1", title: "TL", status: "done" }] },
        ])
            expect((await tools.call("swarm_plan_update", plan)).isError).toBe(true);
        expect(swarm.snapshot().plan).toBeUndefined();

        const disjointShards = await tools.call("swarm_add", {
            name: "tl",
            brief: "disjoint shards",
            tasks: ["part 1", "part 2"],
            scopes: [
                { kind: "lineField", document: 1, lineRange: [1, 5], fields: ["text"] },
                { kind: "lineField", document: 1, lineRange: [6, 10], fields: ["text"] },
            ],
            wake: false,
        });
        expect(disjointShards.isError).toBeUndefined();

        swarm.addWorkers({
            name: "sb-wild",
            brief: "wildcard block",
            scope: { kind: "signBlock", document: 2, allowedStyles: ["StyleA"] },
            wake: false,
        });
        expect(() => swarm.addWorkers({
            name: "sb-named",
            brief: "named block",
            scope: { kind: "signBlock", document: 2, blocks: ["sign-1"], allowedStyles: ["StyleB"] },
            wake: false,
        })).toThrow(/Scope overlap/);

        swarm.addWorkers({ name: "w1", brief: "w1", wake: false });
        swarm.addWorkers({ name: "w2", brief: "w2", wake: false });

        swarm.post({ from: "coordinator", body: "@w1 run" });
        await swarm.settle();
        expect(woken).toEqual(["w1"]);
        const echoMsg = swarm.board.allMessages().find((m) => m.from === "w1")!;
        expect(echoMsg.mentions).toEqual(["all"]);

        swarm.pauseAll();
        swarm.post({ from: "coordinator", body: "@w2 queued while paused" });
        await swarm.settle();
        expect(woken).toEqual(["w1"]);
        swarm.resumeAll();
        await swarm.settle();
        expect(woken).toEqual(["w1", "w2"]);

        const multiMsg = swarm.post({
            from: "w2",
            channel: "#qa",
            body: "Screenshot: hikari://clips/s1 | @01:02.500 L10 First\nClip: hikari://clips/c2 | @02:03.000 L20 Second",
        });
        expect(swarm.snapshot().qaTimeline).toHaveLength(2);
        expect(swarm.snapshot().qaTimeline.map((e) => [e.seq, e.artifactIndex])).toEqual([
            [multiMsg.seq, 0],
            [multiMsg.seq, 1],
        ]);
        swarm.setQaStatus(multiMsg.seq, "approved", undefined, 1);
        expect(swarm.snapshot().qaTimeline[0]?.status).toBe("pending");
        expect(swarm.snapshot().qaTimeline[1]?.status).toBe("approved");
    });

    test("turn completing while paused still posts its reply and wakes pendingWake on resumeAll", async () => {
        const turn1Started = deferred<void>();
        const turn1Gate = deferred<WorkerTurnResult>();
        const turns: string[][] = [];

        const swarm = new SwarmRuntime({
            sessionId: "sess-paused-complete",
            coordinatorModel: { providerId: "anthropic", model: "claude-sonnet-4-6" },
            coordinatorMode: "auto",
            runWorkerTurn: async (ctx) => {
                turns.push(ctx.unreadMessages.map((m) => m.body));
                if (turns.length === 1) {
                    turn1Started.resolve();
                    return turn1Gate.promise;
                }
                return { replyText: "follow-up handled after resume" };
            },
        });

        swarm.addWorkers({
            name: "tl-1",
            brief: "Initial slice",
            scope: { kind: "lineField", document: 1, lineRange: [1, 10], fields: ["text"] },
        });
        await turn1Started.promise;

        swarm.pauseAll();
        swarm.post({ from: "coordinator", body: "@tl-1 fix honorific after resume" });

        turn1Gate.resolve({ replyText: "initial slice finished while paused" });
        await swarm.settle();

        expect(swarm.board.allMessages().some((m) => m.body === "initial slice finished while paused")).toBe(true);
        expect(turns).toHaveLength(1);
        expect(swarm.snapshot().workers[0]?.state).toBe("waiting");

        swarm.resumeAll();
        await swarm.settle();

        expect(turns).toHaveLength(2);
        expect(turns[1]).toEqual(["@tl-1 fix honorific after resume"]);
        expect(swarm.board.allMessages().some((m) => m.body === "follow-up handled after resume")).toBe(true);
    });
});
