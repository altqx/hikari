import { describe, expect, test } from "bun:test";
import { McpError } from "../../src/mcp/errors";
import { kProtocolVersion, McpServer } from "../../src/mcp/server";
import {
    buildEpisodeSwarmBlueprint,
    honyaLiveSnapshotFromReference,
    initializeEpisodeSwarm,
    SwarmRuntime,
    SwarmTools,
    type LineFieldName,
    type SwarmClock,
    type SwarmEvent,
    type SwarmScope,
    type SwarmTimerHandle,
    type WorkerTurnContext,
    type WorkerTurnResult,
} from "../../src/swarm";
import type { OperationName, Operations } from "../../src/tools/api.gen";
import type { HikariCalls } from "../../src/tools/toolset";
import { auditLine } from "../../src/translate/audit";
import { ProjectReference, withData, type ProjectFileName } from "../../src/translate/honya";

class VirtualClock implements SwarmClock {
    private currentMs = 2_000_000;
    private nextId = 1;
    private readonly timers = new Map<number, { dueMs: number; fn: () => void }>();

    now(): number {
        return this.currentMs;
    }

    schedule(fn: () => void, ms: number): SwarmTimerHandle {
        const id = this.nextId++;
        this.timers.set(id, { dueMs: this.currentMs + ms, fn });
        return { cancel: () => { this.timers.delete(id); } };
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

interface DocLine {
    id: number;
    style: string;
    source: string;
    text: string;
}

interface ReviewEntry {
    worker: string;
    revision: number;
    undo: () => void;
}

/** Deterministic in-memory subtitle document enforcing `SwarmScope` and per-worker atomic rebase/undo. */
class ScopedEpisodeDoc {
    revision = 1;
    readonly lines = new Map<number, DocLine>();
    readonly hssBlocks = new Map<string, string>();
    readonly reviews: ReviewEntry[] = [];
    private nextId = 5;

    constructor(initial: DocLine[]) {
        for (const line of initial)
            this.lines.set(line.id, { ...line });
    }

    applyLineText(
        worker: string,
        scope: SwarmScope,
        baseRevision: number,
        updates: { id: number; field: LineFieldName; value: string }[],
    ): { rebased: boolean; revision: number } {
        if (scope.kind !== "lineField")
            throw new Error(`scope_violation: ${worker} (${scope.kind}) cannot edit dialogue fields`);
        for (const u of updates) {
            if (!scope.fields.includes(u.field))
                throw new Error(`scope_violation: ${worker} may not write field "${u.field}"`);
            const inRange = scope.lineRange ? u.id >= scope.lineRange[0] && u.id <= scope.lineRange[1] : false;
            const inLines = scope.lines ? scope.lines.includes(u.id) : false;
            if (!inRange && !inLines)
                throw new Error(`scope_violation: ${worker} may not write line ${u.id}`);
        }
        const before = updates.map((u) => ({ id: u.id, text: this.lines.get(u.id)!.text }));
        for (const u of updates)
            this.lines.get(u.id)!.text = u.value;
        const rebased = baseRevision < this.revision;
        this.revision++;
        this.reviews.push({
            worker,
            revision: this.revision,
            undo: () => {
                for (const prev of before)
                    this.lines.get(prev.id)!.text = prev.text;
            },
        });
        return { rebased, revision: this.revision };
    }

    applySignInsert(
        worker: string,
        scope: SwarmScope,
        baseRevision: number,
        blockId: string,
        style: string,
        text: string,
        hssSource: string,
    ): { rebased: boolean; revision: number; lineId: number } {
        if (scope.kind !== "signBlock")
            throw new Error(`scope_violation: ${worker} (${scope.kind}) cannot insert signs`);
        if (scope.blocks?.length && !scope.blocks.includes(blockId))
            throw new Error(`scope_violation: ${worker} does not own block "${blockId}"`);
        if (scope.allowedStyles?.length && !scope.allowedStyles.includes(style))
            throw new Error(`scope_violation: ${worker} does not own style "${style}"`);
        const lineId = this.nextId++;
        const prevBlock = this.hssBlocks.get(blockId);
        this.lines.set(lineId, { id: lineId, style, source: "", text });
        this.hssBlocks.set(blockId, hssSource);
        const rebased = baseRevision < this.revision;
        this.revision++;
        this.reviews.push({
            worker,
            revision: this.revision,
            undo: () => {
                this.lines.delete(lineId);
                if (prevBlock === undefined)
                    this.hssBlocks.delete(blockId);
                else
                    this.hssBlocks.set(blockId, prevBlock);
            },
        });
        return { rebased, revision: this.revision, lineId };
    }
}

describe("episode-swarm end-to-end", () => {
    test("runs full 4-stage episode swarm (glossary -> concurrent sharded TL+TS -> visual QC fix -> mux) with Honya audit & undo", async () => {
        const clock = new VirtualClock();
        const events: SwarmEvent[] = [];
        const turnsByWorker = new Map<string, number>();

        const honyaFiles: Partial<Record<ProjectFileName, string>> = {
            "PROJECT.md": withData("# Project\n", { synopsis: "Fantasy guild episode 4." }),
            "GLOSSARY.md": withData("# Glossary\n", {
                terms: [
                    {
                        jp_term: "魔王",
                        translated_term: "Demon King",
                        policy: "hard_locked",
                        forbidden_translations: ["Dark Lord"],
                    },
                ],
            }),
            "CHARACTERS.md": withData("# Characters\n", {
                characters: [
                    { id: "hero", jp_name: "アレン", translated_name: "Allen", speech_style: "direct" },
                ],
            }),
            "STYLE.md": "# Style\nKeep dialogue natural and concise.\n",
        };
        let activeRef = new ProjectReference(honyaFiles);

        const doc = new ScopedEpisodeDoc([
            { id: 1, style: "Default", source: "⟦1⟧魔王が現れた！", text: "⟦1⟧魔王が現れた！" },
            { id: 2, style: "Default", source: "黒騎士もそこにいる。", text: "黒騎士もそこにいる。" },
            { id: 3, style: "Default", source: "アレン、行くぞ。", text: "アレン、行くぞ。" },
            { id: 4, style: "Default", source: "了解だ。", text: "了解だ。" },
        ]);

        const blueprint = buildEpisodeSwarmBlueprint({
            episodeTitle: "Episode 04 — Demon King's Bakery",
            document: 1,
            projectDir: "/projects/ep04",
            acts: [
                { id: "act1", title: "Act 1", lineRange: [1, 2] },
                { id: "act2", title: "Act 2", lineRange: [3, 4] },
            ],
            signs: [
                {
                    id: "shop",
                    title: "Shop signboard",
                    blocks: ["sign-shop"],
                    allowedStyles: ["Sign"],
                    timeRange: [20_000, 26_000],
                },
            ],
            muxOutputs: ["out/ep04.mkv"],
            includeMonitor: true,
        });

        expect(blueprint.plan.groups.map((g) => g.title)).toEqual([
            "Translation",
            "TLC",
            "Typesetting",
            "Timing",
            "QC",
            "Mux",
        ]);
        expect(blueprint.qcWorker.scope).toEqual({ kind: "readOnly" });
        expect(blueprint.qcWorker.model?.model).toBe("gpt-6.3-astra");
        expect(blueprint.monitorWorker?.scope).toEqual({ kind: "readOnly" });

        const stage2BaseRevision = doc.revision;
        const rebasedFlags = new Map<string, boolean>();
        let muxPlanVerified = false;
        let insertedSignLineId = 0;

        const swarm = new SwarmRuntime({
            swarmId: "swarm-ep04",
            sessionId: "coord-ep04",
            coordinatorModel: blueprint.models.coordinator,
            coordinatorMode: "auto",
            maxActiveWorkers: 4,
            clock,
            monitor: { intervalMs: 60_000, stallThresholdMs: 120_000 },
            onEvent: (event) => events.push(event),
            runWorkerTurn: async (ctx: WorkerTurnContext): Promise<WorkerTurnResult> => {
                const turn = (turnsByWorker.get(ctx.worker.name) ?? 0) + 1;
                turnsByWorker.set(ctx.worker.name, turn);

                switch (ctx.worker.name) {
                case "glossary-bible": {
                    const updatedTerms = [
                        ...activeRef.terms,
                        {
                            jp_term: "黒騎士",
                            translated_term: "Black Knight",
                            policy: "hard_locked" as const,
                            forbidden_translations: ["Shadow Knight"],
                        },
                    ];
                    honyaFiles["GLOSSARY.md"] = withData("# Glossary\n", { terms: updatedTerms });
                    activeRef = new ProjectReference(honyaFiles);
                    activeRef.addCharacter({ source: "リナ", target: "Rina", speech: "polite" });
                    for (const file of activeRef.changedFiles())
                        honyaFiles[file.name] = file.data;
                    activeRef = new ProjectReference(honyaFiles);

                    const badAttempt = auditLine(1, doc.lines.get(1)!.source, "⟦1⟧The Dark Lord appeared!", activeRef);
                    expect(badAttempt.length).toBeGreaterThanOrEqual(2);
                    const badBraces = auditLine(1, doc.lines.get(1)!.source, "⟦1⟧{\\i1}The Demon King appeared!", activeRef);
                    expect(badBraces.some((f) => f.issue.includes("braces"))).toBe(true);

                    const projected = honyaLiveSnapshotFromReference(activeRef, { auditFindings: [] });
                    swarm.syncHonyaSnapshot(projected.snapshot, projected.entries);
                    return {
                        postChannel: "#bible",
                        postTo: ["coordinator"],
                        replyText: "@coordinator Locked GLOSSARY.md (2 locked terms) and CHARACTERS.md (2 characters).",
                    };
                }

                case "honya-translator-1": {
                    const t1 = "⟦1⟧The Demon King has appeared!";
                    const t2 = "The Black Knight is there too.";
                    const findings = [
                        ...auditLine(1, doc.lines.get(1)!.source, t1, activeRef),
                        ...auditLine(2, doc.lines.get(2)!.source, t2, activeRef),
                    ];
                    expect(findings).toEqual([]);

                    expect(() => doc.applyLineText(ctx.worker.name, ctx.worker.scope, stage2BaseRevision, [
                        { id: 3, field: "text", value: "Cross-shard violation" },
                    ])).toThrow(/scope_violation/);
                    expect(() => doc.applyLineText(ctx.worker.name, ctx.worker.scope, stage2BaseRevision, [
                        { id: 1, field: "style", value: "Sign" },
                    ])).toThrow(/scope_violation/);

                    const res = doc.applyLineText(ctx.worker.name, ctx.worker.scope, stage2BaseRevision, [
                        { id: 1, field: "text", value: t1 },
                        { id: 2, field: "text", value: t2 },
                    ]);
                    rebasedFlags.set(ctx.worker.name, res.rebased);
                    return {
                        postChannel: "#translation",
                        postTo: ["coordinator"],
                        replyText: "@coordinator Act 1 translated and auditLine clean.",
                    };
                }

                case "honya-translator-2": {
                    const t3 = "Allen, let's go.";
                    const t4 = "Understood.";
                    const findings = [
                        ...auditLine(3, doc.lines.get(3)!.source, t3, activeRef),
                        ...auditLine(4, doc.lines.get(4)!.source, t4, activeRef),
                    ];
                    expect(findings).toEqual([]);

                    const res = doc.applyLineText(ctx.worker.name, ctx.worker.scope, stage2BaseRevision, [
                        { id: 3, field: "text", value: t3 },
                        { id: 4, field: "text", value: t4 },
                    ]);
                    rebasedFlags.set(ctx.worker.name, res.rebased);
                    return {
                        postChannel: "#translation",
                        postTo: ["coordinator"],
                        replyText: "@coordinator Act 2 translated and auditLine clean.",
                    };
                }

                case "typesetter-1": {
                    if (turn === 1) {
                        expect(() => doc.applyLineText(ctx.worker.name, ctx.worker.scope, stage2BaseRevision, [
                            { id: 1, field: "text", value: "Typesetter touching dialogue" },
                        ])).toThrow(/scope_violation/);
                        const inserted = doc.applySignInsert(
                            ctx.worker.name,
                            ctx.worker.scope,
                            stage2BaseRevision,
                            "sign-shop",
                            "Sign",
                            "{\\an5\\pos(640,180)}DEMON KING BAKERY",
                            "line sign-shop { style = Sign }",
                        );
                        insertedSignLineId = inserted.lineId;
                        rebasedFlags.set(ctx.worker.name, inserted.rebased);
                        return {
                            postChannel: "#qa",
                            postTo: ["coordinator"],
                            replyText: `@coordinator Sign ready at L${inserted.lineId}.`,
                        };
                    }
                    doc.lines.get(insertedSignLineId)!.text = "{\\an5\\pos(640,174)\\blur0.8}DEMON KING BAKERY";
                    return {
                        postChannel: "#qa",
                        postTo: ["qc-verifier"],
                        replyText: `Screenshot: hikari://clips/ep04-sign-01-fixed | @00:21.500 L${insertedSignLineId} Shifted 6px up with soft blur`,
                    };
                }

                case "qc-verifier": {
                    expect(() => doc.applyLineText(ctx.worker.name, ctx.worker.scope, doc.revision, [
                        { id: 1, field: "text", value: "ReadOnly violation" },
                    ])).toThrow(/scope_violation/);
                    if (turn === 1) {
                        return {
                            postChannel: "#qa",
                            postTo: ["coordinator"],
                            replyText: [
                                `Screenshot: hikari://clips/ep04-sign-01-frame | @00:21.000 L${insertedSignLineId} Shop sign initial frame`,
                                `Clip: hikari://clips/ep04-sign-01-clip | @00:20.000 L${insertedSignLineId} Burned clip check (libass)`,
                            ].join("\n"),
                        };
                    }
                    return {
                        postChannel: "#qa",
                        postTo: ["coordinator"],
                        replyText: "@coordinator QC PASS: fixed screenshot verified.",
                    };
                }

                case "muxer": {
                    const snap = swarm.snapshot();
                    expect(snap.honya?.auditClean).toBe(true);
                    expect(snap.qaTimeline.every((e) => e.status === "approved" || e.status === "fix_requested")).toBe(true);
                    muxPlanVerified = true;
                    return {
                        postChannel: "#mux",
                        postTo: ["coordinator"],
                        replyText: "@coordinator fonts_audit clean, mux_plan ready for out/ep04.mkv.",
                    };
                }

                default:
                    return { replyText: "ok" };
                }
            },
        });

        initializeEpisodeSwarm(swarm, blueprint, { wakeGlossary: true });
        await swarm.settle();

        const afterStage1 = swarm.snapshot();
        expect(afterStage1.honya).toEqual({
            glossaryTerms: 2,
            lockedTerms: 2,
            characters: 2,
            conflictCount: 0,
            unconfirmedLines: 0,
            auditFindings: 0,
            auditClean: true,
        });
        expect(events.some((e) => e.event === "honya_updated" && e.snapshot?.auditClean === true)).toBe(true);

        swarm.post({
            from: "coordinator",
            channel: "#general",
            to: ["honya-translator-1", "honya-translator-2", "typesetter-1"],
            body: "@honya-translator-1 @honya-translator-2 @typesetter-1 Begin Stage 2 production.",
        });
        await swarm.settle();

        expect(rebasedFlags.get("honya-translator-1")).toBe(false);
        expect(rebasedFlags.get("honya-translator-2")).toBe(true);
        expect(rebasedFlags.get("typesetter-1")).toBe(true);
        expect(doc.reviews.map((r) => r.worker)).toEqual([
            "honya-translator-1",
            "honya-translator-2",
            "typesetter-1",
        ]);
        expect(doc.hssBlocks.get("sign-shop")).toBe("line sign-shop { style = Sign }");

        swarm.post({
            from: "coordinator",
            channel: "#qa",
            to: ["qc-verifier"],
            body: "@qc-verifier Run visual QA with video_frame and media_burn_clip.",
        });
        await swarm.settle();

        const afterQc1 = swarm.snapshot();
        expect(afterQc1.qaTimeline).toHaveLength(2);
        expect(afterQc1.qaTimeline[0]).toMatchObject({
            worker: "qc-verifier",
            kind: "screenshot",
            uri: "hikari://clips/ep04-sign-01-frame",
            timestampMs: 21_000,
            lineId: insertedSignLineId,
        });
        expect(afterQc1.qaTimeline[1]).toMatchObject({
            worker: "qc-verifier",
            kind: "clip",
            uri: "hikari://clips/ep04-sign-01-clip",
            timestampMs: 20_000,
            lineId: insertedSignLineId,
        });

        const clipEntry = afterQc1.qaTimeline[1]!;
        swarm.setQaStatus(afterQc1.qaTimeline[0]!.seq, "approved", undefined, 0);
        swarm.setQaStatus(clipEntry.seq, "fix_requested", "Shift sign 6px up", 1);
        swarm.post({
            from: "coordinator",
            channel: "#qa",
            to: ["typesetter-1"],
            body: "@typesetter-1 Apply the #qa fix and re-post Screenshot.",
        });
        await swarm.settle();

        expect(turnsByWorker.get("typesetter-1")).toBe(2);
        expect(turnsByWorker.get("honya-translator-1")).toBe(1);
        expect(turnsByWorker.get("honya-translator-2")).toBe(1);

        const afterFix = swarm.snapshot();
        const fixedShot = afterFix.qaTimeline.find((e) => e.uri === "hikari://clips/ep04-sign-01-fixed")!;
        expect(fixedShot).toBeDefined();
        swarm.setQaStatus(fixedShot.seq, "approved", undefined, fixedShot.artifactIndex);

        swarm.post({
            from: "coordinator",
            channel: "#mux",
            to: ["muxer"],
            body: "@muxer QA approved and Honya audit clean. Prepare mux_plan.",
        });
        await swarm.settle();
        expect(muxPlanVerified).toBe(true);

        const completedPlan = structuredClone(blueprint.plan);
        for (const group of completedPlan.groups)
            group.status = "done";
        for (const task of completedPlan.tasks)
            task.status = "done";
        swarm.updatePlan(completedPlan);
        swarm.markDone("Episode 04 complete");

        const finalSnap = swarm.snapshot();
        expect(finalSnap.state).toBe("done");
        expect(finalSnap.plan?.groups.every((g) => g.status === "done")).toBe(true);
        expect(finalSnap.honya?.auditClean).toBe(true);

        const finalAudit = [1, 2, 3, 4].flatMap((id) => {
            const line = doc.lines.get(id)!;
            return auditLine(id, line.source, line.text, activeRef);
        });
        expect(finalAudit).toEqual([]);

        const tsReview = doc.reviews.find((r) => r.worker === "typesetter-1")!;
        tsReview.undo();
        expect(doc.lines.has(insertedSignLineId)).toBe(false);
        expect(doc.hssBlocks.has("sign-shop")).toBe(false);
        expect(doc.lines.get(1)!.text).toBe("⟦1⟧The Demon King has appeared!");
        expect(doc.lines.get(3)!.text).toBe("Allen, let's go.");
    });

    test("blueprint rejects overlapping scopes and SEP-2640 exposes episode-swarm cleanly with traversal protection", async () => {
        expect(() => buildEpisodeSwarmBlueprint({
            episodeTitle: "Overlap Ep",
            document: 1,
            projectDir: "/projects/ep04",
            acts: [
                { id: "a1", title: "Act 1", lineRange: [1, 10] },
                { id: "a2", title: "Act 2", lineRange: [10, 20] },
            ],
        })).toThrow(/scope overlap/i);

        expect(() => buildEpisodeSwarmBlueprint({
            episodeTitle: "Overlap Signs",
            document: 1,
            projectDir: "/projects/ep04",
            acts: [{ id: "a1", title: "Act 1", lineRange: [1, 10] }],
            signs: [
                { id: "s1", title: "Sign 1", blocks: ["sign-a"] },
                { id: "s2", title: "Sign 2", blocks: ["sign-a"] },
            ],
        })).toThrow(/scope overlap/i);

        const ha1: HikariCalls = {
            call: async <O extends OperationName>(operation: O): Promise<Operations[O]["result"]> => {
                if (operation === "skills.list")
                    return { skills: [] } as never;
                throw new Error(`Unexpected HA1 call: ${operation}`);
            },
        };
        const mcp = new McpServer(() => ha1, { name: "hikarisub", title: "HikariSub", version: "1" });
        const meta = {
            "io.modelcontextprotocol/protocolVersion": kProtocolVersion,
            "io.modelcontextprotocol/clientCapabilities": {},
            "io.modelcontextprotocol/clientInfo": { name: "test", version: "1.0" },
        };
        const send = async (id: number, method: string, params: Record<string, unknown> = {}) => {
            const answer = await mcp.message("conn-ep", JSON.stringify({
                jsonrpc: "2.0",
                id,
                method,
                params: { ...params, _meta: meta },
            }));
            return { status: answer.status, reply: JSON.parse(answer.reply!) };
        };

        const listed = await send(1, "skills/list");
        const names = listed.reply.result.skills.map((s: { name: string }) => s.name);
        expect(names).toContain("episode-swarm");

        const manifest = await send(2, "skills/get", { name: "episode-swarm" });
        expect(manifest.status).toBe(200);
        const files = manifest.reply.result.files as { path: string; uri: string; size: number; sha256: string }[];
        expect(files.map((f) => f.path)).toEqual([
            "SKILL.md",
            "references/honya-protocol.md",
            "references/roles.md",
            "references/workflow-and-qa.md",
        ]);
        for (const entry of files) {
            const read = await send(3, "resources/read", { uri: entry.uri });
            expect(read.status).toBe(200);
            const content = read.reply.result.contents[0];
            expect(Buffer.byteLength(content.text, "utf8")).toBe(entry.size);
            expect(new Bun.CryptoHasher("sha256").update(content.text).digest("hex")).toBe(entry.sha256);
            expect(content._meta["hikari/grantsPermission"]).toBe(false);
        }

        for (const badUri of [
            "skill://episode-swarm/../translation/SKILL.md",
            "skill://episode-swarm/references/../../etc/passwd",
            "skill://episode-swarm/%2e%2e/SKILL.md",
            "skill://episode-swarm/references\\roles.md",
        ]) {
            const bad = await send(4, "resources/read", { uri: badUri });
            expect(bad.status).toBe(400);
            expect(bad.reply.error.code).toBe(McpError.invalidParams);
        }

        const prompt = await send(5, "prompts/get", {
            name: "episode-swarm",
            arguments: { episode: "Episode 04", language: "English" },
        });
        expect(prompt.status).toBe(200);
        expect(prompt.reply.result.messages[0].content.text).toContain("skill://episode-swarm/SKILL.md");
        expect(prompt.reply.result.messages[0].content.text).toContain("Episode 04");
    });

    test("hardens Honya projection, blueprint validation, swarm_status honya exposure, and muxer font scope contract", async () => {
        const malformedRef = new ProjectReference({
            "GLOSSARY.md": withData("# Glossary\n", {
                terms: [
                    { jp_term: "   ", translated_term: "Blank", policy: "hard_locked" },
                    {
                        jp_term: " 魔王 ",
                        translated_term: "Old Demon",
                        policy: "preferred",
                        context_rule: 42,
                        gloss: { bad: true },
                    },
                    {
                        jp_term: "魔王",
                        translated_term: "Demon King",
                        policy: "hard_locked",
                        context_rule: "Royal title",
                        gloss: 999,
                    },
                    {
                        jp_term: "異世界",
                        translated_term: "Another World",
                        policy: "experimental_unknown_policy",
                        context_rule: true,
                    },
                ],
            }),
            "CHARACTERS.md": withData("# Characters\n", {
                characters: [{ id: "allen", jp_name: "アレン", translated_name: "Allen" }],
            }),
        });

        const projected = honyaLiveSnapshotFromReference(malformedRef, {
            unconfirmedLines: Number.NaN,
            conflictTerms: new Set([" 異世界 "]),
            proposedBy: new Map([[" 魔王 ", "glossary-bible"]]),
        });
        expect(projected.entries).toEqual([
            {
                term: "魔王",
                translation: "Demon King",
                policy: "locked",
                notes: "Royal title",
                proposedBy: "glossary-bible",
                conflict: false,
            },
            {
                term: "異世界",
                translation: "Another World",
                policy: "preferred",
                conflict: true,
            },
        ]);
        expect(projected.snapshot).toEqual({
            glossaryTerms: 2,
            lockedTerms: 1,
            characters: 1,
            conflictCount: 1,
            unconfirmedLines: 0,
            auditFindings: 0,
            auditClean: false,
        });
        for (const badUnconfirmed of [-5, Number.POSITIVE_INFINITY, Number.NaN]) {
            expect(honyaLiveSnapshotFromReference(malformedRef, { unconfirmedLines: badUnconfirmed }).snapshot.unconfirmedLines)
                .toBe(0);
        }
        expect(honyaLiveSnapshotFromReference(malformedRef, { unconfirmedLines: 3.9 }).snapshot.unconfirmedLines).toBe(3);

        const runtime = new SwarmRuntime({
            swarmId: "swarm-status-honya",
            sessionId: "sess-status-honya",
            coordinatorModel: { providerId: "anthropic", model: "claude-sonnet-4-6" },
            coordinatorMode: "auto",
        });
        runtime.syncHonyaSnapshot(projected.snapshot, projected.entries);
        const snap = runtime.snapshot();
        expect(snap.honyaBible).toHaveLength(snap.honya!.glossaryTerms);

        const tools = new SwarmTools(() => runtime, "coordinator", () => true);
        const statusRes = await tools.call("swarm_status", {});
        expect(statusRes.isError).toBeUndefined();
        expect(statusRes.structuredContent?.honya).toEqual(projected.snapshot);
        expect(statusRes.structuredContent?.honyaBible).toEqual(projected.entries);

        const baseConfig = {
            episodeTitle: "Episode 05",
            document: 1,
            projectDir: "/projects/ep05",
            acts: [{ id: "act1", title: "Act 1", lineRange: [1, 10] as [number, number] }],
        };
        for (const badRange of [
            [2000, 1000],
            [1000, 1000],
            [-10, 500],
            [Number.NaN, 500],
            [0, 10.5],
        ] as [number, number][]) {
            expect(() => buildEpisodeSwarmBlueprint({
                ...baseConfig,
                signs: [{ id: "s1", title: "Sign", timeRange: badRange }],
            })).toThrow(/Invalid timeRange/);
            expect(() => buildEpisodeSwarmBlueprint({
                ...baseConfig,
                karaoke: { timeRange: badRange },
            })).toThrow(/Invalid timeRange/);
        }

        expect(() => buildEpisodeSwarmBlueprint({
            ...baseConfig,
            acts: [
                { id: "act1", title: "Act 1", lineRange: [1, 5] },
                { id: " act1 ", title: "Act 1 Dup", lineRange: [6, 10] },
            ],
        })).toThrow(/Duplicate episode swarm act id/);
        expect(() => buildEpisodeSwarmBlueprint({
            ...baseConfig,
            acts: [{ id: "   ", title: "Blank", lineRange: [1, 5] }],
        })).toThrow(/act requires a non-empty id/);
        expect(() => buildEpisodeSwarmBlueprint({
            ...baseConfig,
            signs: [
                { id: "sign-1", title: "S1", blocks: ["b1"] },
                { id: "sign-1", title: "S2", blocks: ["b2"] },
            ],
        })).toThrow(/Duplicate episode swarm sign id/);
        expect(() => buildEpisodeSwarmBlueprint({
            ...baseConfig,
            signs: [{ id: "   ", title: "Blank", blocks: ["b1"] }],
        })).toThrow(/sign requires a non-empty id/);
        expect(() => buildEpisodeSwarmBlueprint({
            ...baseConfig,
            signs: [{ id: "s1", title: "S1", blocks: ["  "] }],
        })).toThrow(/Invalid empty entry/);
        expect(() => buildEpisodeSwarmBlueprint({
            ...baseConfig,
            signs: [{ id: "s1", title: "S1", allowedStyles: [""] }],
        })).toThrow(/Invalid empty entry/);
        expect(() => buildEpisodeSwarmBlueprint({
            ...baseConfig,
            muxOutputs: ["out/ep05.mkv", "   "],
        })).toThrow(/Invalid empty entry/);

        const valid = buildEpisodeSwarmBlueprint({
            ...baseConfig,
            muxOutputs: [" out/ep05.mkv "],
        });
        expect(valid.muxWorker?.scope).toEqual({ kind: "muxOutput", outputPaths: ["out/ep05.mkv"] });
        expect(valid.muxWorker?.brief).toContain("fonts_audit");
        expect(valid.muxWorker?.brief).toContain("escalate to @coordinator");
    });
});
