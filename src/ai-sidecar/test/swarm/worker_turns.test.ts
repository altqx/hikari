import { describe, expect, test } from "bun:test";

import { ErrorCode, Method, type SwarmTurnParams, type SwarmTurnResult } from "../../src/protocol";
import { RpcError } from "../../src/rpc";
import { appWorkerTurns, SwarmRuntime } from "../../src/swarm";

const model = { providerId: "p", model: "m" };

const finished = (text: string): SwarmTurnResult => ({ childSessionId: "c1", status: "done", stoppedFor: "", text, detail: "",
    usage: { inputTokens: 100, outputTokens: 20 }, costUsd: 0.25 });

function swarmOn(turn: (params: SwarmTurnParams) => Promise<SwarmTurnResult>, maxActiveWorkers = 4) {
    const turns: SwarmTurnParams[] = [];
    const stops: unknown[] = [];
    const reports: string[] = [];
    const queued: string[][] = [];
    const swarm = new SwarmRuntime({
        sessionId: "t1",
        coordinatorModel: model,
        coordinatorMode: "auto",
        maxActiveWorkers,
        onQueued: (_, __, workers) => queued.push(workers.map(({ worker }) => worker)),
        reportToCoordinator: (_, text) => reports.push(text),
        runWorkerTurn: appWorkerTurns(async (method, params) => {
            if (method === Method.swarmTurnStop) {
                stops.push(params);
                return null;
            }
            turns.push(params as SwarmTurnParams);
            return turn(params as SwarmTurnParams);
        }),
    });
    return { swarm, turns, stops, reports, queued };
}

describe("a swarm's workers", () => {
    test("run in the app, post their reports, and wake the coordinator once all of them wait", async () => {
        const { swarm, turns, reports } = swarmOn(async ({ worker }) => finished(`${worker} is done`));
        swarm.addWorkers({ name: "tl", role: "Translator", brief: "Translate Act 1" });
        swarm.addWorkers({ name: "qc", brief: "Check Act 1" });
        await swarm.settle();

        expect(turns.map((turn) => turn.worker)).toEqual(["tl", "qc"]);
        expect(turns[0]).toMatchObject({ sessionId: "t1", role: "Translator", model, scope: { kind: "readOnly" } });
        expect(turns[0]!.prompt).toContain("Translate Act 1");
        expect(reports).toHaveLength(1);
        expect(reports[0]).toContain("tl is done");
        expect(reports[0]).toContain("qc is done");
        expect(swarm.snapshot().budget).toMatchObject({ spentUsd: 0.5 });

        swarm.post({ from: "coordinator", to: ["tl"], body: "Now Act 2" });
        await swarm.settle();
        expect(turns[2]!.prompt).toContain("Now Act 2");
        expect(turns[2]!.prompt).not.toContain("Translate Act 1");
    });

    test("a refused turn reaches the coordinator, and the next one still carries the brief", async () => {
        let refusals = 1;
        const { swarm, turns, reports } = swarmOn(async () => {
            if (refusals-- > 0)
                throw new RpcError(ErrorCode.taskRefused, "Another task holds those Lines.", { code: "scope_overlap" });
            return finished("ok");
        });
        swarm.addWorkers({ name: "tl", brief: "Translate Act 1" });
        await swarm.settle();
        expect(reports.join()).toContain("Another task holds those Lines.");
        swarm.post({ from: "coordinator", to: ["tl"], body: "Try again" });
        await swarm.settle();
        expect(turns[1]!.prompt).toContain("Translate Act 1");
        expect(turns[1]!.prompt).toContain("Try again");
    });

    test("a cost cap stops every worker", async () => {
        const { swarm } = swarmOn(async () => ({ ...finished(""), status: "stopped", stoppedFor: "cap" }), 1);
        swarm.addWorkers({ name: "a", brief: "x" });
        swarm.addWorkers({ name: "b", brief: "y" });
        await swarm.settle();
        expect(swarm.snapshot().workers.map((worker) => worker.state)).toEqual(["stopped", "stopped"]);
    });

    test("a paused worker's turn is stopped in the app, and the next one waits until that turn has ended", async () => {
        const answers: ((result: SwarmTurnResult) => void)[] = [];
        const { swarm, turns, stops } = swarmOn(() => new Promise((resolve) => answers.push(resolve)));
        const flush = () => new Promise((resolve) => setTimeout(resolve, 0));
        swarm.addWorkers({ name: "tl", brief: "Translate Act 1" });
        await flush();
        swarm.pauseWorker("tl", "hold on");
        expect(stops).toEqual([{ sessionId: "t1", swarmId: swarm.swarmId, worker: "tl" }]);
        swarm.resumeWorker("tl");
        await flush();
        expect(turns).toHaveLength(1);
        answers[0]!({ ...finished(""), status: "stopped", stoppedFor: "stopped" });
        await flush();
        expect(turns).toHaveLength(2);
        answers[1]!(finished("ok"));
        await swarm.settle();
        expect(swarm.snapshot().workers[0]!.state).toBe("waiting");
    });

    test("a worker paused before the app started its turn still gets its brief on resume", async () => {
        const refuse: ((error: Error) => void)[] = [];
        const { swarm, turns } = swarmOn(() => new Promise((_, reject) => refuse.push(reject)));
        const flush = () => new Promise((resolve) => setTimeout(resolve, 0));
        swarm.addWorkers({ name: "tl", brief: "Translate Act 1" });
        await flush();
        swarm.pauseWorker("tl", "hold on");
        swarm.resumeWorker("tl");
        refuse[0]!(new RpcError(ErrorCode.taskRefused, "Stopped.", { code: "stopped" }));
        await flush();
        expect(turns[1]!.prompt).toContain("Translate Act 1");
        swarm.stopAll();
        refuse[1]!(new RpcError(ErrorCode.taskRefused, "Stopped.", { code: "stopped" }));
        await swarm.settle();
    });

    test("a turn names the workers that wait for a slot", async () => {
        const { swarm, turns, queued } = swarmOn(async () => finished("ok"), 1);
        swarm.addWorkers({ name: "tl", brief: "Translate", tasks: ["Act 1", "Act 2"] });
        await swarm.settle();
        expect(queued).toEqual([["tl-2"]]);
        expect(turns[0]!.queued).toEqual([expect.objectContaining({ worker: "tl-2", prompt: expect.stringContaining("Act 2") })]);
        expect(turns[1]!.queued).toEqual([]);
    });

    test("a stopped swarm goes on with the same workers, but not against the user's emergency stop", async () => {
        const { swarm, turns } = swarmOn(async () => finished("ok"));
        swarm.addWorkers({ name: "tl", brief: "Translate Act 1" });
        await swarm.settle();
        swarm.stopWorkers("The user stopped the swarm.");
        expect(swarm.reopen()).toBe(true);
        swarm.post({ from: "coordinator", to: ["tl"], body: "Go on" });
        await swarm.settle();
        expect(turns).toHaveLength(2);

        swarm.stopAll();
        expect(() => swarm.reopen()).toThrow(/user stopped/);
        swarm.handleCommand({ command: "post_message", to: ["tl"], body: "Go on after all" });
        await swarm.settle();
        expect(turns).toHaveLength(3);
    });

    test("a report too long for one message cuts each post and says where the rest is", async () => {
        const { swarm, reports } = swarmOn(async ({ worker }) => finished(`${worker} ${"訳".repeat(5000)}`));
        swarm.addWorkers({ name: "tl", brief: "Translate", tasks: ["Act 1", "Act 2"] });
        await swarm.settle();
        const report = reports.at(-1)!;
        expect(Buffer.byteLength(report)).toBeLessThan(12_000);
        expect(report).toContain("tl-1 訳");
        expect(report).toContain("tl-2 訳");
        expect(report.match(/\[cut: swarm_status since \d+ has the rest\]/g)).toHaveLength(2);
    });
});
