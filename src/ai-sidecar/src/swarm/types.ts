import type { AgentModeId, SessionModel } from "../protocol";
import type { Message, Usage } from "../providers/types";

export type LineFieldName =
    | "text"
    | "translation"
    | "style"
    | "start"
    | "end"
    | "tags"
    | "layer"
    | "actor"
    | "effect"
    | "comment"
    | "margins"
    | "unconfirmed";

export type SwarmScope =
    | {
        kind: "lineField";
        document: number;
        lines?: number[];
        lineRange?: [number, number];
        fields: LineFieldName[];
    }
    | {
        kind: "signBlock";
        document: number;
        blocks?: string[];
        allowedStyles?: string[];
        timeRange?: [number, number];
        mayInsert?: boolean;
        mayEditOwnLines?: boolean;
    }
    | {
        kind: "honyaFiles";
        projectDir: string;
        allowedPaths?: string[];
    }
    | { kind: "readOnly" }
    | {
        kind: "muxOutput";
        outputPaths: string[];
    };

export type SwarmRunState = "running" | "paused" | "done" | "stopped" | "failed";
export type WorkerState = "waiting" | "working" | "paused" | "stopped" | "killed";
export type SwarmTaskStatus = "pending" | "in_progress" | "done" | "blocked" | "failed";
export type QaArtifactKind = "screenshot" | "clip";
export type QaStatus = "pending" | "approved" | "fix_requested";
export type HonyaTermPolicy = "locked" | "preferred" | "forbidden" | "do_not_translate";

export interface SwarmGoal {
    title: string;
    line: string;
}

export interface SwarmGroup {
    id: string;
    title: string;
    status: SwarmTaskStatus;
    taskIds: string[];
}

export interface SwarmTaskItem {
    id: string;
    title: string;
    status: SwarmTaskStatus;
    owner?: string;
    groupId?: string;
    note?: string;
}

export interface SwarmPlan {
    goal: SwarmGoal;
    groups: SwarmGroup[];
    tasks: SwarmTaskItem[];
}

export interface WorkerTokenUsage {
    inputTokens: number;
    outputTokens: number;
    totalTokens: number;
    costUsd: number;
}

export interface WorkerSnapshot {
    name: string;
    role: string;
    spawnedBy?: string;
    model: SessionModel;
    mode: AgentModeId;
    state: WorkerState;
    scope: SwarmScope;
    scopeLabel: string;
    channels: string[];
    tokens: WorkerTokenUsage;
    readSeq: number;
    lastPostSeq: number;
    currentTask?: string;
    historyLength: number;
}

export interface BoardMessage {
    seq: number;
    timestampMs: number;
    from: string;
    channel: string;
    mentions: string[];
    body: string;
    artifactSeqs?: number[];
}

export interface QaTimelineEntry {
    seq: number;
    artifactIndex: number;
    worker: string;
    kind: QaArtifactKind;
    uri: string;
    timestampMs: number;
    lineId?: number;
    caption: string;
    status: QaStatus;
    fixSeq?: number;
}

export interface HonyaBibleEntry {
    term: string;
    translation: string;
    policy: HonyaTermPolicy;
    notes?: string;
    proposedBy?: string;
    conflict?: boolean;
}

export interface HonyaCharacterEntry {
    name: string;
    translatedName: string;
    pronouns?: string;
    honorific?: string;
    speechStyle?: string;
    notes?: string;
}

export interface HonyaLiveSnapshot {
    glossaryTerms: number;
    lockedTerms: number;
    characters: number;
    conflictCount: number;
    unconfirmedLines: number;
    auditFindings: number;
    auditClean: boolean;
}

export interface SwarmBudgetConfig {
    maxTokens?: number;
    maxCostUsd?: number;
    dailyRemainingUsd?: number;
}

export interface SwarmBudgetSnapshot {
    inputTokens: number;
    outputTokens: number;
    totalTokens: number;
    spentUsd: number;
    maxTokens?: number;
    maxCostUsd?: number;
    dailyRemainingUsd?: number;
    exceeded: boolean;
    exceededReason?: string;
}

export interface SwarmSnapshot {
    swarmId: string;
    sessionId: string;
    title: string;
    state: SwarmRunState;
    coordinatorModel: SessionModel;
    coordinatorMode: AgentModeId;
    maxActiveWorkers: number;
    plan?: SwarmPlan;
    workers: WorkerSnapshot[];
    boardHeadSeq: number;
    board: BoardMessage[];
    qaTimeline: QaTimelineEntry[];
    honyaBible: HonyaBibleEntry[];
    honya?: HonyaLiveSnapshot;
    honyaCharacters?: HonyaCharacterEntry[];
    budget: SwarmBudgetSnapshot;
    reason?: string;
}

export type SwarmEvent =
    | { event: "snapshot"; swarmId: string; snapshot: SwarmSnapshot }
    | { event: "title_updated"; swarmId: string; title: string; goal?: SwarmGoal }
    | { event: "plan_updated"; swarmId: string; plan: SwarmPlan }
    | { event: "worker_updated"; swarmId: string; worker: WorkerSnapshot }
    | { event: "board_posted"; swarmId: string; message: BoardMessage }
    | { event: "qa_updated"; swarmId: string; entry: QaTimelineEntry }
    | { event: "honya_updated"; swarmId: string; entries: HonyaBibleEntry[]; snapshot?: HonyaLiveSnapshot }
    | { event: "budget_updated"; swarmId: string; budget: SwarmBudgetSnapshot }
    | { event: "state_changed"; swarmId: string; state: SwarmRunState; reason?: string };

export type SwarmCommand =
    | { command: "pause_all" }
    | { command: "resume_all" }
    | { command: "stop_all"; reason?: string }
    | { command: "pause_worker"; worker: string; reason?: string }
    | { command: "resume_worker"; worker: string }
    | { command: "switch_worker_model"; target: string; model: SessionModel; reason?: string; resume?: boolean }
    | { command: "post_message"; from?: string; channel?: string; to?: string[]; body: string }
    | { command: "kill_worker"; worker: string; reason?: string }
    | { command: "set_qa_status"; seq: number; artifactIndex?: number; status: QaStatus; note?: string }
    | { command: "update_honya_term"; entry: HonyaBibleEntry };

export interface SwarmTimerHandle {
    cancel(): void;
}

export interface SwarmClock {
    now(): number;
    schedule(fn: () => void, ms: number): SwarmTimerHandle;
}

export function defaultSwarmClock(): SwarmClock {
    return {
        now: () => Date.now(),
        schedule(fn, ms) {
            const timer = setTimeout(fn, ms);
            if (typeof timer === "object" && timer !== null && "unref" in timer && typeof timer.unref === "function")
                timer.unref();
            return { cancel: () => clearTimeout(timer) };
        },
    };
}

export interface QueuedWorker {
    worker: string;
    prompt: string;
    model: SessionModel;
    scope: SwarmScope;
}

export interface WorkerTurnContext {
    readonly swarmId: string;
    readonly sessionId: string;
    /** Hands over what the worker hasn't been told yet; empty when it only has to carry on. */
    readonly takePrompt: () => string;
    /** Takes the prompt back, for a turn that never started. */
    readonly returnPrompt: () => void;
    /** The workers that wait for a free slot. */
    readonly queued: () => QueuedWorker[];
    readonly fork?: string;
    readonly worker: WorkerSnapshot;
    readonly unreadMessages: readonly BoardMessage[];
    readonly history: Message[];
    readonly signal: AbortSignal;
}

export interface WorkerTurnResult {
    usage?: Partial<Usage>;
    costUsd?: number;
    replyText?: string;
    postChannel?: string;
    postTo?: string[];
    currentTask?: string;
    appendedHistory?: Message[];
    /** The worker was stopped; `all` also stops the swarm. */
    stopped?: { all: boolean; reason: string };
    failure?: string;
}

export type WorkerTurnRunner = (ctx: WorkerTurnContext) => Promise<WorkerTurnResult>;

export function agentModeRank(mode: AgentModeId): number {
    switch (mode) {
    case "manual": return 0;
    case "auto": return 1;
    case "full": return 2;
    }
}

export function normalizeChannel(channel?: string): string {
    const raw = (channel ?? "#general").trim().toLowerCase();
    const withoutHash = raw.startsWith("#") ? raw.slice(1) : raw;
    if (!/^[a-z0-9][a-z0-9_-]{0,31}$/.test(withoutHash))
        throw new Error(`Invalid swarm channel "${channel ?? ""}"`);
    return `#${withoutHash}`;
}

export function isValidWorkerName(name: string): boolean {
    if (name === "all" || name === "coordinator" || name.startsWith("coordinator-"))
        return false;
    return /^[a-z0-9][a-z0-9_-]{0,23}$/.test(name);
}

export function scopeLabel(scope: SwarmScope): string {
    switch (scope.kind) {
    case "readOnly":
        return "read-only";
    case "lineField": {
        const range = scope.lineRange
            ? `L${scope.lineRange[0]}..${scope.lineRange[1]}`
            : scope.lines?.length
                ? `L[${scope.lines.slice(0, 4).join(",")}${scope.lines.length > 4 ? ",..." : ""}]`
                : "all lines";
        return `doc ${scope.document} ${range} (${scope.fields.join(",")})`;
    }
    case "signBlock": {
        const parts: string[] = [`doc ${scope.document}`];
        if (scope.blocks?.length)
            parts.push(`blocks:${scope.blocks.join(",")}`);
        if (scope.allowedStyles?.length)
            parts.push(`styles:${scope.allowedStyles.join(",")}`);
        if (scope.timeRange)
            parts.push(`${scope.timeRange[0]}..${scope.timeRange[1]}ms`);
        return `signs ${parts.join(" ")}`;
    }
    case "honyaFiles":
        return `honya:${scope.allowedPaths?.length ? scope.allowedPaths.join(",") : scope.projectDir}`;
    case "muxOutput":
        return `mux:${scope.outputPaths.join(",")}`;
    }
}

function lineSetsOverlap(
    aLines: number[] | undefined,
    aRange: [number, number] | undefined,
    bLines: number[] | undefined,
    bRange: [number, number] | undefined,
): boolean {
    const aAll = !aLines?.length && !aRange;
    const bAll = !bLines?.length && !bRange;
    if (aAll || bAll)
        return true;
    if (aRange && bRange && aRange[0] <= bRange[1] && bRange[0] <= aRange[1])
        return true;
    if (aLines && bLines) {
        const set = new Set(aLines);
        if (bLines.some((id) => set.has(id)))
            return true;
    }
    if (aLines && bRange && aLines.some((id) => id >= bRange[0] && id <= bRange[1]))
        return true;
    if (bLines && aRange && bLines.some((id) => id >= aRange[0] && id <= aRange[1]))
        return true;
    return false;
}

function normalizedRelPath(p: string): string {
    return p.replaceAll("\\", "/").replace(/^\/+/, "").toLowerCase();
}

export function scopesOverlap(a: SwarmScope, b: SwarmScope): boolean {
    if (a.kind === "readOnly" || b.kind === "readOnly")
        return false;
    if (a.kind === "lineField" && b.kind === "lineField") {
        if (a.document !== b.document)
            return false;
        const fieldsA = new Set(a.fields);
        if (!b.fields.some((f) => fieldsA.has(f)))
            return false;
        return lineSetsOverlap(a.lines, a.lineRange, b.lines, b.lineRange);
    }
    if (a.kind === "signBlock" && b.kind === "signBlock") {
        if (a.document !== b.document)
            return false;
        const aBlocks = a.blocks ?? [];
        const bBlocks = b.blocks ?? [];
        if (aBlocks.length > 0 && bBlocks.length > 0) {
            const set = new Set(aBlocks);
            return bBlocks.some((id) => set.has(id));
        }
        if (aBlocks.length > 0 || bBlocks.length > 0)
            return true;
        const aStyles = a.allowedStyles ?? [];
        const bStyles = b.allowedStyles ?? [];
        if (aStyles.length > 0 && bStyles.length > 0) {
            const set = new Set(aStyles.map((s) => s.toLowerCase()));
            if (!bStyles.some((s) => set.has(s.toLowerCase())))
                return false;
        }
        if (a.timeRange && b.timeRange)
            return a.timeRange[0] < b.timeRange[1] && b.timeRange[0] < a.timeRange[1];
        return true;
    }
    if (a.kind === "honyaFiles" && b.kind === "honyaFiles") {
        if (normalizedRelPath(a.projectDir) !== normalizedRelPath(b.projectDir))
            return false;
        const aPaths = a.allowedPaths ?? [];
        const bPaths = b.allowedPaths ?? [];
        if (aPaths.length === 0 || bPaths.length === 0)
            return true;
        const set = new Set(aPaths.map(normalizedRelPath));
        return bPaths.some((p) => set.has(normalizedRelPath(p)));
    }
    if (a.kind === "muxOutput" && b.kind === "muxOutput") {
        const set = new Set(a.outputPaths.map(normalizedRelPath));
        return b.outputPaths.some((p) => set.has(normalizedRelPath(p)));
    }
    return false;
}
