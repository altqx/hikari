import { randomBytes } from "node:crypto";
import type { AgentModeId, SessionModel } from "../protocol";
import type { Message, Usage } from "../providers/types";
import { type PlanUpdatePatch, SharedBoard } from "./board";
import { type MonitorNudge, SwarmMonitor, type SwarmMonitorOptions } from "./monitor";
import {
    type BoardMessage,
    type QueuedWorker,
    type HonyaBibleEntry,
    type HonyaLiveSnapshot,
    type QaStatus,
    type QaTimelineEntry,
    type SwarmBudgetConfig,
    type SwarmBudgetSnapshot,
    type SwarmClock,
    type SwarmCommand,
    type SwarmEvent,
    type SwarmGoal,
    type SwarmPlan,
    type SwarmRunState,
    type SwarmScope,
    type SwarmSnapshot,
    type WorkerSnapshot,
    type WorkerState,
    type WorkerTokenUsage,
    type WorkerTurnRunner,
    agentModeRank,
    defaultSwarmClock,
    isValidWorkerName,
    normalizeChannel,
    scopeLabel,
    scopesOverlap,
} from "./types";

export const kDefaultMaxActiveWorkers = 4;
export const kMaxUnattendedWakes = 40;
const kReportBytes = 11_000;
const kPostOverheadBytes = 120;
const kLeastPostBytes = 80;

export interface SwarmRuntimeOptions {
    swarmId?: string;
    sessionId: string;
    title?: string;
    coordinatorModel: SessionModel;
    coordinatorMode: AgentModeId;
    maxActiveWorkers?: number;
    budget?: SwarmBudgetConfig;
    clock?: SwarmClock;
    monitor?: SwarmMonitorOptions;
    onEvent?: (event: SwarmEvent) => void;
    runWorkerTurn?: WorkerTurnRunner;
    onQueued?: (sessionId: string, swarmId: string, queued: QueuedWorker[]) => void;
    reportToCoordinator?: (sessionId: string, text: string) => void;
    cancelMcpTasks?: () => void;
    coordinatorHistory?: () => readonly Message[];
}

export interface AddWorkerSpec {
    name: string;
    role?: string;
    brief: string;
    model?: SessionModel;
    mode?: AgentModeId;
    scope?: SwarmScope;
    scopes?: SwarmScope[];
    channels?: string[];
    fork?: string;
    n?: number;
    tasks?: string[];
    currentTask?: string;
    wake?: boolean;
}

export interface SwitchModelSpec {
    target: string;
    model: SessionModel;
    reason?: string;
    resume?: boolean;
}

interface WorkerRecord {
    name: string;
    role: string;
    spawnedBy: string;
    model: SessionModel;
    mode: AgentModeId;
    state: WorkerState;
    scope: SwarmScope;
    channels: string[];
    history: Message[];
    tokens: WorkerTokenUsage;
    readSeq: number;
    lastPostSeq: number;
    currentTask?: string;
    abort?: AbortController;
    pendingWake: boolean;
    fork?: string;
    toldLength: number;
}

function cloneHistory(messages: readonly Message[]): Message[] {
    return messages.map((m) => structuredClone(m));
}

function digest(messages: readonly BoardMessage[]): string {
    return messages.map((m) => `#${m.seq} [${m.channel}] ${m.from}: ${m.body}`).join("\n");
}

const utf8Length = (text: string) => Buffer.byteLength(text, "utf8");

function reportDigest(messages: readonly BoardMessage[]): string {
    if (utf8Length(digest(messages)) <= kReportBytes)
        return digest(messages);
    const share = Math.max(kLeastPostBytes, Math.floor(kReportBytes / messages.length) - kPostOverheadBytes);
    return digest(messages.map((message) => utf8Length(message.body) <= share ? message : {
        ...message,
        body: `${new TextDecoder().decode(Buffer.from(message.body).subarray(0, share)).replace(/\uFFFD+$/, "")}… `
            + `[cut: swarm_status since ${message.seq - 1} has the rest]`,
    }));
}

function isExternalAgent(model: SessionModel): boolean {
    return model.providerId.startsWith("agent:");
}

function untold(worker: WorkerRecord): string {
    return worker.history.slice(worker.toldLength)
        .filter((message) => message.author === "user")
        .flatMap((message) => message.parts.flatMap((part) => part.type === "text" ? [part.text] : []))
        .join("\n\n");
}

function usageTokens(usage?: Partial<Usage>): { input: number; output: number } {
    return {
        input: Math.max(0, usage?.inputTokens ?? 0),
        output: Math.max(0, usage?.outputTokens ?? 0),
    };
}

/**
 * Coordinates one `$swarm` instance: monotonic `#seq` shared board, zero-cost sleeping workers,
 * `@mention` wakeup routing, concurrency capping, strict mode ceiling, live model switching,
 * aggregated budget enforcement, stall monitor, and global Emergency Stop All.
 */
export class SwarmRuntime {
    readonly swarmId: string;
    readonly sessionId: string;
    readonly board = new SharedBoard();
    readonly monitor?: SwarmMonitor;

    private title: string;
    private state: SwarmRunState = "running";
    private reason?: string;
    private coordinatorModel: SessionModel;
    private coordinatorMode: AgentModeId;
    private readonly maxActiveWorkers: number;
    private readonly budgetConfig: SwarmBudgetConfig;
    private readonly clock: SwarmClock;
    private readonly onEvent?: (event: SwarmEvent) => void;
    private readonly runWorkerTurn?: WorkerTurnRunner;
    private readonly onQueued?: SwarmRuntimeOptions["onQueued"];
    private readonly reportToCoordinator?: (sessionId: string, text: string) => void;
    private readonly cancelMcpTasks?: () => void;
    private readonly coordinatorHistory?: () => readonly Message[];

    private readonly workers = new Map<string, WorkerRecord>();
    private readonly wakeQueue: string[] = [];
    private readonly qaTimeline: QaTimelineEntry[] = [];
    private readonly honyaBible = new Map<string, HonyaBibleEntry>();
    private honyaLive?: HonyaLiveSnapshot;
    private readonly activePromises = new Set<Promise<void>>();

    private coordinatorSeq = 0;
    private unattendedWakes = 0;
    private totalInputTokens = 0;
    private totalOutputTokens = 0;
    private spentUsd = 0;
    private budgetExceeded = false;
    private isHeldByUser = false;
    private budgetExceededReason?: string;

    constructor(options: SwarmRuntimeOptions) {
        this.swarmId = options.swarmId ?? `swarm-${randomBytes(4).toString("hex")}`;
        this.sessionId = options.sessionId;
        this.title = options.title ?? "";
        this.coordinatorModel = { ...options.coordinatorModel };
        this.coordinatorMode = options.coordinatorMode;
        this.maxActiveWorkers = Math.max(1, options.maxActiveWorkers ?? kDefaultMaxActiveWorkers);
        this.budgetConfig = { ...(options.budget ?? {}) };
        this.clock = options.clock ?? defaultSwarmClock();
        this.onEvent = options.onEvent;
        this.runWorkerTurn = options.runWorkerTurn;
        this.onQueued = options.onQueued;
        this.reportToCoordinator = options.reportToCoordinator;
        this.cancelMcpTasks = options.cancelMcpTasks;
        this.coordinatorHistory = options.coordinatorHistory;

        if (options.monitor) {
            this.monitor = new SwarmMonitor(
                () => this.snapshot(),
                (nudge) => this.handleMonitorNudge(nudge),
                { clock: this.clock, ...options.monitor },
            );
        }
        this.emit({ event: "snapshot", swarmId: this.swarmId, snapshot: this.snapshot() });
    }

    get runState(): SwarmRunState {
        return this.state;
    }

    setCoordinatorMode(mode: AgentModeId): void {
        if (this.coordinatorMode === mode)
            return;
        this.coordinatorMode = mode;
        this.emit({ event: "snapshot", swarmId: this.swarmId, snapshot: this.snapshot() });
    }

    setCoordinatorModel(model: SessionModel): void {
        if (this.coordinatorModel.providerId === model.providerId && this.coordinatorModel.model === model.model)
            return;
        this.coordinatorModel = { ...model };
        this.emit({ event: "snapshot", swarmId: this.swarmId, snapshot: this.snapshot() });
    }

    coordinatorRead(messages: readonly BoardMessage[]): void {
        const seen = new Set(messages.map((message) => message.seq));
        for (const { seq } of this.board.read({ since: this.coordinatorSeq })) {
            if (!seen.has(seq))
                return;
            this.coordinatorSeq = seq;
        }
    }

    setTitle(title: string, goal?: SwarmGoal, caller = "coordinator"): { title: string; plan?: SwarmPlan } {
        if (caller !== "coordinator")
            throw new Error(`Only coordinator may call swarm_title (called by "${caller}").`);
        const trimmed = title.trim();
        if (!trimmed)
            throw new Error("swarm_title requires a non-empty title.");
        this.title = trimmed;
        let plan: SwarmPlan | undefined;
        if (goal) {
            plan = this.board.updatePlan({ goal });
            this.emit({ event: "plan_updated", swarmId: this.swarmId, plan });
        }
        this.emit({ event: "title_updated", swarmId: this.swarmId, title: this.title, ...(goal ? { goal } : {}) });
        return { title: this.title, ...(plan ? { plan } : {}) };
    }

    updatePlan(patch: PlanUpdatePatch): SwarmPlan {
        const plan = this.board.updatePlan(patch);
        this.emit({ event: "plan_updated", swarmId: this.swarmId, plan });
        return plan;
    }

    addWorkers(spec: AddWorkerSpec, caller = "coordinator"): WorkerSnapshot[] {
        if (caller !== "coordinator")
            throw new Error(`Only the coordinator may add workers; ask it on the board (called by "${caller}").`);
        this.assertCanDispatch();
        if (!spec.brief || !spec.brief.trim())
            throw new Error("swarm_add requires a non-empty brief.");
        if (spec.n !== undefined && spec.tasks !== undefined)
            throw new Error("swarm_add accepts either n or tasks, not both.");
        if (spec.scope !== undefined && spec.scopes !== undefined)
            throw new Error("swarm_add accepts either scope or scopes, not both.");

        const callerMode = this.resolveCallerMode(caller);
        const requestedMode = spec.mode ?? callerMode;
        if (agentModeRank(requestedMode) > agentModeRank(callerMode)) {
            throw new Error(
                `Mode escalation denied: worker mode "${requestedMode}" exceeds caller "${caller}" mode "${callerMode}".`,
            );
        }

        const targets = this.resolveShardTargets(spec);
        const targetScopes = this.resolveShardScopes(targets.length, spec.scope, spec.scopes);
        const channels = this.resolveChannels(spec.channels);
        const baseModel = spec.model ? { ...spec.model } : { ...this.coordinatorModel };
        if (spec.fork && isExternalAgent(baseModel))
            throw new Error("An external agent can't start from another conversation. Leave out fork and put what it needs in the brief.");
        const forkedHistory = this.resolveForkHistory(spec.fork);

        for (let i = 0; i < targets.length; i++) {
            const item = targets[i]!;
            const scope = targetScopes[i]!;
            if (!isValidWorkerName(item.name))
                throw new Error(`Invalid worker name "${item.name}".`);
            if (this.workers.has(item.name))
                throw new Error(`Worker "${item.name}" already exists.`);
            for (let j = i + 1; j < targets.length; j++) {
                if (scopesOverlap(scope, targetScopes[j]!)) {
                    throw new Error(
                        `Scope overlap between sharded workers "${item.name}" and "${targets[j]!.name}".`,
                    );
                }
            }
            for (const existing of this.workers.values()) {
                if (existing.state === "killed")
                    continue;
                if (scopesOverlap(existing.scope, scope)) {
                    throw new Error(
                        `Scope overlap: "${item.name}" (${scopeLabel(scope)}) overlaps active worker "${existing.name}" (${scopeLabel(existing.scope)}).`,
                    );
                }
            }
        }

        const created: WorkerSnapshot[] = [];
        for (let i = 0; i < targets.length; i++) {
            const item = targets[i]!;
            const scope = targetScopes[i]!;
            const record: WorkerRecord = {
                name: item.name,
                role: spec.role?.trim() || spec.name,
                spawnedBy: caller,
                model: { ...baseModel },
                mode: requestedMode,
                state: "waiting",
                scope: structuredClone(scope),
                channels: [...channels],
                history: cloneHistory(forkedHistory),
                tokens: { inputTokens: 0, outputTokens: 0, totalTokens: 0, costUsd: 0 },
                readSeq: this.board.headSeq,
                lastPostSeq: 0,
                currentTask: item.taskLabel ?? spec.currentTask,
                pendingWake: false,
                ...(spec.fork ? { fork: spec.fork } : {}),
                toldLength: forkedHistory.length,
            };
            this.workers.set(item.name, record);
            const snap = this.workerSnapshot(record);
            this.emit({ event: "worker_updated", swarmId: this.swarmId, worker: snap });
            created.push(snap);

            const body = item.taskLabel
                ? `@${item.name} ${spec.brief.trim()}\nSlice: ${item.taskLabel}`
                : `@${item.name} ${spec.brief.trim()}`;
            if (spec.wake !== false) {
                this.post({ from: caller, channel: channels[0], to: [item.name], body });
            } else {
                record.history.push({ author: "user", parts: [{ type: "text", text: body }] });
            }
        }
        return created.map((w) => this.workerSnapshot(this.workers.get(w.name)!));
    }

    post(input: { from: string; channel?: string; to?: string[]; body: string }): BoardMessage {
        if (!input.body.trim())
            throw new Error("swarm_post requires a non-empty message body.");
        const { message, artifacts } = this.board.post({
            from: input.from,
            channel: input.channel,
            to: input.to,
            body: input.body,
            timestampMs: this.clock.now(),
        });
        const sender = this.workers.get(input.from);
        if (sender) {
            sender.lastPostSeq = message.seq;
            this.emit({ event: "worker_updated", swarmId: this.swarmId, worker: this.workerSnapshot(sender) });
        }
        this.monitor?.noteActivity(message.seq);
        this.emit({ event: "board_posted", swarmId: this.swarmId, message });

        for (const entry of artifacts) {
            this.qaTimeline.push(entry);
            this.emit({ event: "qa_updated", swarmId: this.swarmId, entry: structuredClone(entry) });
        }

        if (message.from === "user") {
            this.release();
            if (this.state === "stopped" && this.mentionedWorkers(message).length > 0)
                this.reopen();
        }
        if ((this.state === "running" || this.state === "paused") && !this.budgetExceeded) {
            if (message.from === "coordinator" || message.from === "user")
                this.unattendedWakes = 0;
            for (const worker of this.mentionedWorkers(message)) {
                if (++this.unattendedWakes > kMaxUnattendedWakes)
                    break;
                if (this.state === "running")
                    this.wakeWorker(worker);
                else
                    this.queuePausedWake(worker);
            }
        }
        if (message.mentions.includes("coordinator") && message.from !== "coordinator" && this.state === "running")
            this.report();
        return message;
    }

    switchModel(spec: SwitchModelSpec, caller = "coordinator"): { switched: string[]; model: SessionModel } {
        const targets = this.resolveModelTargets(spec.target, caller);
        if (targets.length === 0)
            throw new Error(`No swarm member matches "${spec.target}".`);

        for (const target of targets) {
            if (target === "coordinator") {
                if (caller !== "coordinator")
                    throw new Error(`Worker "${caller}" cannot switch coordinator's model.`);
                continue;
            }
            const worker = this.workers.get(target)!;
            if (caller !== "coordinator" && worker.name !== caller && worker.spawnedBy !== caller) {
                throw new Error(
                    `Worker "${caller}" is not authorized to switch model for "${worker.name}".`,
                );
            }
            if (worker.state === "working")
                throw new Error(`Worker "${worker.name}" is currently working; switch its model once it is waiting or stopped.`);
            if (worker.state === "killed")
                throw new Error(`Worker "${worker.name}" is killed and cannot switch models.`);
        }

        const switched: string[] = [];
        let coordinatorSwitched = false;
        for (const target of targets) {
            if (target === "coordinator") {
                this.coordinatorModel = { ...spec.model };
                coordinatorSwitched = true;
                switched.push("coordinator");
                continue;
            }
            const worker = this.workers.get(target)!;
            worker.model = { ...spec.model };
            const why = spec.reason ? ` (${spec.reason})` : "";
            const next = isExternalAgent(spec.model)
                ? "The earlier conversation may be missing: read the board and ask @coordinator for what you need."
                : "Continue with existing history.";
            const notice = `Model switched to ${spec.model.providerId}/${spec.model.model}${why}. ${next}`;
            worker.history.push({ author: "user", parts: [{ type: "text", text: notice }] });
            if (worker.state === "stopped" && this.state === "running")
                worker.state = "waiting";
            this.emit({ event: "worker_updated", swarmId: this.swarmId, worker: this.workerSnapshot(worker) });
            switched.push(worker.name);
            if (spec.resume !== false && this.state === "running" && !this.budgetExceeded)
                this.wakeWorker(worker);
        }
        if (coordinatorSwitched)
            this.emit({ event: "snapshot", swarmId: this.swarmId, snapshot: this.snapshot() });
        return { switched, model: { ...spec.model } };
    }

    killWorker(name: string, reason?: string, caller = "coordinator"): WorkerSnapshot {
        const worker = this.workers.get(name);
        if (!worker)
            throw new Error(`Unknown worker "${name}".`);
        if (caller !== "coordinator" && worker.spawnedBy !== caller) {
            throw new Error(
                `Worker "${caller}" is not authorized to kill "${name}" (spawned by "${worker.spawnedBy}").`,
            );
        }
        if (worker.state === "killed")
            return this.workerSnapshot(worker);
        worker.pendingWake = false;
        const idx = this.wakeQueue.indexOf(name);
        if (idx !== -1) {
            this.wakeQueue.splice(idx, 1);
            worker.pendingWake = true;
        }
        worker.abort?.abort(new Error(reason ?? "Worker killed"));
        worker.abort = undefined;
        worker.state = "killed";
        const snap = this.workerSnapshot(worker);
        this.emit({ event: "worker_updated", swarmId: this.swarmId, worker: snap });
        return snap;
    }

    pauseWorker(name: string, reason?: string): WorkerSnapshot {
        const worker = this.workers.get(name);
        if (!worker)
            throw new Error(`Unknown worker "${name}".`);
        if (worker.state === "killed")
            throw new Error(`Worker "${name}" is killed and cannot be paused.`);
        if (worker.state === "paused")
            return this.workerSnapshot(worker);
        const idx = this.wakeQueue.indexOf(name);
        if (idx !== -1) {
            this.wakeQueue.splice(idx, 1);
            worker.pendingWake = true;
        }
        if (worker.state === "working") {
            worker.abort?.abort(new Error(reason ?? "Worker paused"));
            worker.abort = undefined;
            worker.pendingWake = true;
        }
        worker.state = "paused";
        const snap = this.workerSnapshot(worker);
        this.emit({ event: "worker_updated", swarmId: this.swarmId, worker: snap });
        return snap;
    }

    resumeWorker(name: string): WorkerSnapshot {
        const worker = this.workers.get(name);
        if (!worker)
            throw new Error(`Unknown worker "${name}".`);
        if (worker.state === "killed")
            throw new Error(`Worker "${name}" is killed and cannot be resumed.`);
        if (worker.state !== "paused" && worker.state !== "stopped")
            return this.workerSnapshot(worker);
        this.release();
        if (this.state === "stopped" && this.reopen())
            worker.pendingWake = true;
        worker.state = "waiting";
        const snap = this.workerSnapshot(worker);
        this.emit({ event: "worker_updated", swarmId: this.swarmId, worker: snap });
        if (worker.pendingWake && this.state === "running" && !this.budgetExceeded) {
            worker.pendingWake = false;
            this.wakeWorker(worker);
        }
        return snap;
    }

    pauseAll(): void {
        if (this.state !== "running")
            return;
        this.state = "paused";
        this.monitor?.stop();
        this.emit({ event: "state_changed", swarmId: this.swarmId, state: this.state });
    }

    resumeAll(): void {
        if (this.state !== "paused")
            return;
        if (this.budgetExceeded)
            throw new Error(this.budgetExceededReason ?? "Swarm budget exceeded.");
        this.state = "running";
        this.emit({ event: "state_changed", swarmId: this.swarmId, state: this.state });
        for (const worker of this.workers.values()) {
            if (worker.pendingWake && worker.state === "waiting") {
                worker.pendingWake = false;
                if (!this.wakeQueue.includes(worker.name))
                    this.wakeQueue.push(worker.name);
            }
        }
        this.drainWakeQueue();
        this.reportWhenIdle();
    }

    /** Lets the coordinator go on with a swarm that the user stopped, from their next message on. */
    release(): void {
        this.isHeldByUser = false;
    }

    /** Runs a stopped swarm again; its workers stay stopped until someone mentions them. */
    reopen(): boolean {
        if (this.isHeldByUser)
            throw new Error("The user stopped this swarm. Wait for their next message.");
        if (this.state !== "stopped" || this.budgetExceeded || this.workers.size === 0)
            return false;
        this.state = "running";
        this.reason = undefined;
        this.emit({ event: "state_changed", swarmId: this.swarmId, state: this.state });
        return true;
    }

    stopAll(reason = "Emergency stop"): void {
        this.isHeldByUser = true;
        this.stopWorkers(reason);
        this.cancelMcpTasks?.();
    }

    stopWorkers(reason: string): void {
        this.state = "stopped";
        this.reason = reason;
        this.wakeQueue.length = 0;
        this.monitor?.stop();
        for (const worker of this.workers.values()) {
            worker.pendingWake = false;
            if (worker.state === "working") {
                worker.abort?.abort(new Error(reason));
                worker.abort = undefined;
                worker.state = "stopped";
                this.emit({ event: "worker_updated", swarmId: this.swarmId, worker: this.workerSnapshot(worker) });
            } else if (worker.state === "waiting" || worker.state === "paused") {
                worker.state = "stopped";
                this.emit({ event: "worker_updated", swarmId: this.swarmId, worker: this.workerSnapshot(worker) });
            }
        }
        this.emit({ event: "state_changed", swarmId: this.swarmId, state: this.state, reason });
    }

    markDone(reason?: string): void {
        this.state = "done";
        this.reason = reason;
        this.wakeQueue.length = 0;
        this.monitor?.stop();
        this.emit({ event: "state_changed", swarmId: this.swarmId, state: this.state, ...(reason ? { reason } : {}) });
    }

    private assertCanTakePosts(): void {
        if (this.state === "done" || this.budgetExceeded)
            throw new Error("This swarm has ended, so its workers can't take messages any more.");
    }

    setQaStatus(seq: number, status: QaStatus, note?: string, artifactIndex = 0): QaTimelineEntry {
        const entry = this.qaTimeline.find((item) => item.seq === seq && item.artifactIndex === artifactIndex);
        if (!entry)
            throw new Error(`No QA timeline entry at #${seq}[${artifactIndex}].`);
        entry.status = status;
        if (status === "fix_requested") {
            const detail = note?.trim() ? note.trim() : "Please inspect and fix this artifact.";
            const msg = this.post({
                from: "user",
                channel: "#qa",
                to: [entry.worker],
                body: `@${entry.worker} [fix #${entry.seq}] ${detail}`,
            });
            entry.fixSeq = msg.seq;
        }
        this.emit({ event: "qa_updated", swarmId: this.swarmId, entry: structuredClone(entry) });
        return structuredClone(entry);
    }

    updateHonyaTerm(entry: HonyaBibleEntry): HonyaBibleEntry[] {
        const key = entry.term.trim();
        if (!key)
            throw new Error("Honya bible entry requires a non-empty term.");
        this.honyaBible.set(key, { ...entry, term: key });
        const entries = [...this.honyaBible.values()].map((e) => ({ ...e }));
        const snapshot = this.recomputeHonyaSnapshot(entries);
        this.emit({ event: "honya_updated", swarmId: this.swarmId, entries, snapshot });
        return entries;
    }

    syncHonyaSnapshot(update: Partial<HonyaLiveSnapshot>, entries?: readonly HonyaBibleEntry[]): HonyaLiveSnapshot {
        if (entries) {
            this.honyaBible.clear();
            for (const entry of entries) {
                const key = entry.term.trim();
                if (key)
                    this.honyaBible.set(key, { ...entry, term: key });
            }
        }
        const currentEntries = [...this.honyaBible.values()].map((e) => ({ ...e }));
        const snapshot = this.recomputeHonyaSnapshot(currentEntries, update);
        this.emit({ event: "honya_updated", swarmId: this.swarmId, entries: currentEntries, snapshot });
        return { ...snapshot };
    }

    private recomputeHonyaSnapshot(
        entries: readonly HonyaBibleEntry[],
        override?: Partial<HonyaLiveSnapshot>,
    ): HonyaLiveSnapshot {
        const prev = this.honyaLive;
        const sanitize = (v: number | undefined, fallback: number) =>
            typeof v === "number" && Number.isFinite(v) && v >= 0 ? Math.floor(v) : fallback;
        const glossaryTerms = sanitize(override?.glossaryTerms, entries.length);
        const lockedTerms = sanitize(
            override?.lockedTerms,
            entries.filter((e) => e.policy === "locked" || e.policy === "do_not_translate").length,
        );
        const conflictCount = sanitize(
            override?.conflictCount,
            entries.filter((e) => e.conflict === true).length,
        );
        const characters = sanitize(override?.characters, prev?.characters ?? 0);
        const unconfirmedLines = sanitize(override?.unconfirmedLines, prev?.unconfirmedLines ?? 0);
        const auditFindings = sanitize(override?.auditFindings, prev?.auditFindings ?? 0);
        const auditClean = override?.auditClean ?? (auditFindings === 0 && conflictCount === 0);
        this.honyaLive = {
            glossaryTerms,
            lockedTerms,
            characters,
            conflictCount,
            unconfirmedLines,
            auditFindings,
            auditClean,
        };
        return { ...this.honyaLive };
    }

    recordUsage(member: string, usage?: Partial<Usage>, costUsd = 0): SwarmBudgetSnapshot {
        const { input, output } = usageTokens(usage);
        this.totalInputTokens += input;
        this.totalOutputTokens += output;
        this.spentUsd += Math.max(0, costUsd);

        const worker = this.workers.get(member);
        if (worker) {
            worker.tokens.inputTokens += input;
            worker.tokens.outputTokens += output;
            worker.tokens.totalTokens += input + output;
            worker.tokens.costUsd += Math.max(0, costUsd);
            this.emit({ event: "worker_updated", swarmId: this.swarmId, worker: this.workerSnapshot(worker) });
        }

        const budget = this.budgetSnapshot();
        this.emit({ event: "budget_updated", swarmId: this.swarmId, budget });

        if (budget.exceeded && this.state === "running") {
            this.stopAll(budget.exceededReason ?? "Swarm budget cap reached");
        }
        return budget;
    }

    handleCommand(cmd: SwarmCommand): Record<string, unknown> {
        switch (cmd.command) {
        case "pause_all":
            this.pauseAll();
            return { ok: true, state: this.state };
        case "resume_all":
            this.resumeAll();
            return { ok: true, state: this.state };
        case "stop_all":
            this.stopAll(cmd.reason);
            return { ok: true, state: this.state };
        case "pause_worker": {
            const worker = this.pauseWorker(cmd.worker, cmd.reason);
            return { ok: true, worker };
        }
        case "resume_worker": {
            const worker = this.resumeWorker(cmd.worker);
            return { ok: true, worker };
        }
        case "switch_worker_model":
            return { ok: true, ...this.switchModel(cmd) };
        case "post_message": {
            this.assertCanTakePosts();
            const msg = this.post({
                from: cmd.from ?? "user",
                channel: cmd.channel,
                to: cmd.to,
                body: cmd.body,
            });
            return { ok: true, seq: msg.seq };
        }
        case "kill_worker": {
            const worker = this.killWorker(cmd.worker, cmd.reason);
            return { ok: true, worker };
        }
        case "set_qa_status": {
            if (cmd.status === "fix_requested")
                this.assertCanTakePosts();
            const entry = this.setQaStatus(cmd.seq, cmd.status, cmd.note, cmd.artifactIndex ?? 0);
            return { ok: true, entry };
        }
        case "update_honya_term": {
            const entries = this.updateHonyaTerm(cmd.entry);
            return { ok: true, entries };
        }
        }
    }

    workerHistory(name: string): readonly Message[] {
        const worker = this.workers.get(name);
        if (!worker)
            throw new Error(`Unknown worker "${name}".`);
        return cloneHistory(worker.history);
    }

    async settle(): Promise<void> {
        while (this.activePromises.size > 0) {
            await Promise.all([...this.activePromises]);
        }
    }

    snapshot(): SwarmSnapshot {
        return {
            swarmId: this.swarmId,
            sessionId: this.sessionId,
            title: this.title,
            state: this.state,
            coordinatorModel: { ...this.coordinatorModel },
            coordinatorMode: this.coordinatorMode,
            maxActiveWorkers: this.maxActiveWorkers,
            ...(this.board.currentPlan ? { plan: this.board.currentPlan } : {}),
            workers: [...this.workers.values()].map((w) => this.workerSnapshot(w)),
            boardHeadSeq: this.board.headSeq,
            board: this.board.allMessages(),
            qaTimeline: this.qaTimeline.map((e) => structuredClone(e)),
            honyaBible: [...this.honyaBible.values()].map((e) => ({ ...e })),
            ...(this.honyaLive ? { honya: { ...this.honyaLive } } : {}),
            budget: this.budgetSnapshot(),
            ...(this.reason ? { reason: this.reason } : {}),
        };
    }

    private budgetSnapshot(): SwarmBudgetSnapshot {
        const totalTokens = this.totalInputTokens + this.totalOutputTokens;
        if (!this.budgetExceeded) {
            if (this.budgetConfig.maxTokens !== undefined && totalTokens > this.budgetConfig.maxTokens) {
                this.budgetExceeded = true;
                this.budgetExceededReason = `Token budget exceeded (${totalTokens} > ${this.budgetConfig.maxTokens}).`;
            } else if (this.budgetConfig.maxCostUsd !== undefined && this.spentUsd >= this.budgetConfig.maxCostUsd) {
                this.budgetExceeded = true;
                this.budgetExceededReason = `Session cost budget exceeded ($${this.spentUsd.toFixed(4)} >= $${this.budgetConfig.maxCostUsd.toFixed(4)}).`;
            } else if (
                this.budgetConfig.dailyRemainingUsd !== undefined
                && this.spentUsd >= this.budgetConfig.dailyRemainingUsd
            ) {
                this.budgetExceeded = true;
                this.budgetExceededReason = `Daily cost budget exceeded ($${this.spentUsd.toFixed(4)} >= $${this.budgetConfig.dailyRemainingUsd.toFixed(4)}).`;
            }
        }
        return {
            inputTokens: this.totalInputTokens,
            outputTokens: this.totalOutputTokens,
            totalTokens,
            spentUsd: this.spentUsd,
            ...(this.budgetConfig.maxTokens !== undefined ? { maxTokens: this.budgetConfig.maxTokens } : {}),
            ...(this.budgetConfig.maxCostUsd !== undefined ? { maxCostUsd: this.budgetConfig.maxCostUsd } : {}),
            ...(this.budgetConfig.dailyRemainingUsd !== undefined
                ? { dailyRemainingUsd: Math.max(0, this.budgetConfig.dailyRemainingUsd - this.spentUsd) }
                : {}),
            exceeded: this.budgetExceeded,
            ...(this.budgetExceededReason ? { exceededReason: this.budgetExceededReason } : {}),
        };
    }

    private assertCanDispatch(): void {
        if (this.state === "stopped" || this.state === "done" || this.state === "failed")
            throw new Error(`Swarm "${this.swarmId}" is ${this.state} and cannot accept new workers.`);
        if (this.budgetExceeded)
            throw new Error(this.budgetExceededReason ?? "Swarm budget exceeded.");
    }

    private resolveShardTargets(spec: AddWorkerSpec): { name: string; taskLabel?: string }[] {
        if (spec.tasks && spec.tasks.length > 0) {
            return spec.tasks.map((taskLabel, i) => ({
                name: `${spec.name}-${i + 1}`,
                taskLabel,
            }));
        }
        if (spec.n !== undefined) {
            if (!Number.isInteger(spec.n) || spec.n < 1 || spec.n > 32)
                throw new Error("swarm_add: n must be an integer between 1 and 32.");
            if (spec.n === 1)
                return [{ name: spec.name }];
            return Array.from({ length: spec.n }, (_, i) => ({ name: `${spec.name}-${i + 1}` }));
        }
        return [{ name: spec.name }];
    }

    private resolveChannels(channels?: string[]): string[] {
        if (!channels || channels.length === 0)
            return ["#general"];
        const set = new Set<string>(["#general"]);
        for (const ch of channels)
            set.add(normalizeChannel(ch));
        return [...set];
    }

    private resolveForkHistory(fork?: string): readonly Message[] {
        if (!fork)
            return [];
        if (fork === "coordinator")
            return this.coordinatorHistory?.() ?? [];
        const source = this.workers.get(fork);
        if (!source)
            throw new Error(`Cannot fork unknown swarm member "${fork}".`);
        return source.history;
    }

    private resolveCallerMode(caller: string): AgentModeId {
        if (caller === "coordinator")
            return this.coordinatorMode;
        const worker = this.workers.get(caller);
        if (!worker || worker.state === "killed")
            throw new Error(`Unknown or killed caller "${caller}".`);
        return worker.mode;
    }

    private resolveShardScopes(
        count: number,
        scope: SwarmScope | undefined,
        scopes: SwarmScope[] | undefined,
    ): SwarmScope[] {
        if (scopes !== undefined) {
            if (scopes.length !== count)
                throw new Error(`swarm_add: scopes length (${scopes.length}) must match shard count (${count}).`);
            return scopes;
        }
        const shared: SwarmScope = scope ?? { kind: "readOnly" };
        if (count > 1 && shared.kind !== "readOnly") {
            throw new Error(
                "Sharded workers cannot share a writable SwarmScope; provide disjoint per-shard scopes or use readOnly.",
            );
        }
        return Array.from({ length: count }, () => shared);
    }

    private resolveModelTargets(target: string, caller: string): string[] {
        const cleaned = target.trim().toLowerCase();
        if (!cleaned || cleaned === "coordinator")
            return ["coordinator"];
        if (cleaned === "all") {
            return [...this.workers.values()]
                .filter((w) =>
                    w.state !== "killed"
                    && (caller === "coordinator" || w.name === caller || w.spawnedBy === caller))
                .map((w) => w.name);
        }
        if (this.workers.has(cleaned))
            return [cleaned];
        const prefix = `${cleaned}-`;
        return [...this.workers.values()]
            .filter((w) => w.state !== "killed" && w.name.startsWith(prefix))
            .map((w) => w.name);
    }

    private mentionedWorkers(message: BoardMessage): WorkerRecord[] {
        if (message.mentions.length === 0)
            return [];
        const canBroadcastAll = message.from === "coordinator" || message.from === "user";
        const allMentioned = canBroadcastAll && message.mentions.includes("all");
        const out: WorkerRecord[] = [];
        for (const worker of this.workers.values()) {
            if (worker.state === "killed" || worker.name === message.from)
                continue;
            if (!allMentioned && !message.mentions.includes(worker.name))
                continue;
            if (!worker.channels.includes(message.channel) && message.channel !== "#general" && message.channel !== "#qa")
                continue;
            out.push(worker);
        }
        return out;
    }

    private queuePausedWake(worker: WorkerRecord): void {
        if (worker.state === "killed" || !this.runWorkerTurn)
            return;
        if (worker.state === "working" || worker.state === "paused") {
            worker.pendingWake = true;
            return;
        }
        if (!this.wakeQueue.includes(worker.name))
            this.wakeQueue.push(worker.name);
    }

    private activeWorkingCount(): number {
        let count = 0;
        for (const w of this.workers.values()) {
            if (w.state === "working")
                count++;
        }
        return count;
    }

    private wakeWorker(worker: WorkerRecord): void {
        if (worker.state === "killed" || this.state !== "running" || this.budgetExceeded)
            return;
        if (worker.state === "paused") {
            worker.pendingWake = true;
            return;
        }
        if (!this.runWorkerTurn) {
            if (worker.state === "stopped") {
                worker.state = "waiting";
                this.emit({ event: "worker_updated", swarmId: this.swarmId, worker: this.workerSnapshot(worker) });
            }
            return;
        }
        if (worker.state === "working") {
            worker.pendingWake = true;
            return;
        }
        if (worker.state === "stopped")
            worker.state = "waiting";
        if (!this.wakeQueue.includes(worker.name))
            this.wakeQueue.push(worker.name);
        this.drainWakeQueue();
        if (this.wakeQueue.includes(worker.name))
            this.onQueued?.(this.sessionId, this.swarmId, this.queuedWorkers());
    }

    private drainWakeQueue(): void {
        if (this.state !== "running" || this.budgetExceeded || !this.runWorkerTurn)
            return;
        while (this.activeWorkingCount() < this.maxActiveWorkers && this.wakeQueue.length > 0) {
            const nextName = this.wakeQueue.shift()!;
            const worker = this.workers.get(nextName);
            if (!worker || worker.state === "killed" || worker.state === "working" || worker.state === "paused")
                continue;
            this.launchWorkerTurn(worker);
        }
    }

    private newPosts(worker: WorkerRecord): BoardMessage[] {
        return this.board.read({ since: worker.readSeq, channels: [...new Set([...worker.channels, "#general", "#qa"])] });
    }

    private queuedWorkers(): QueuedWorker[] {
        return this.wakeQueue.flatMap((name) => {
            const worker = this.workers.get(name);
            if (!worker)
                return [];
            const unread = this.newPosts(worker).filter((message) => message.from !== name);
            const prompt = [untold(worker), digest(unread)].filter(Boolean).join("\n\n");
            return [{ worker: name, prompt, model: worker.model, scope: worker.scope }];
        });
    }

    private launchWorkerTurn(worker: WorkerRecord): void {
        const runner = this.runWorkerTurn;
        if (!runner)
            return;
        const fetched = this.newPosts(worker);
        const maxSeq = fetched.reduce((acc, m) => Math.max(acc, m.seq), worker.readSeq);
        const unread = fetched.filter((m) => m.from !== worker.name);
        worker.readSeq = maxSeq;
        worker.pendingWake = false;
        worker.state = "working";
        const controller = new AbortController();
        worker.abort = controller;
        this.emit({ event: "worker_updated", swarmId: this.swarmId, worker: this.workerSnapshot(worker) });

        if (unread.length > 0) {
            worker.history.push({ author: "user", parts: [{ type: "text", text: digest(unread) }] });
        }

        let toldBefore = worker.toldLength;

        const runPromise = Promise.resolve()
            .then(() =>
                runner({
                    swarmId: this.swarmId,
                    sessionId: this.sessionId,
                    takePrompt: () => {
                        const prompt = untold(worker);
                        toldBefore = worker.toldLength;
                        worker.toldLength = worker.history.length;
                        return prompt;
                    },
                    returnPrompt: () => {
                        worker.toldLength = Math.min(worker.toldLength, toldBefore);
                    },
                    queued: () => this.queuedWorkers(),
                    ...(worker.fork ? { fork: worker.fork } : {}),
                    worker: this.workerSnapshot(worker),
                    unreadMessages: unread,
                    history: worker.history,
                    signal: controller.signal,
                }),
            )
            .then((result) => {
                if (result.usage || result.costUsd)
                    this.recordUsage(worker.name, result.usage, result.costUsd ?? 0);
                if (worker.abort !== controller)
                    return;
                if (result.failure !== undefined)
                    throw new Error(result.failure);
                worker.abort = undefined;
                if (result.stopped) {
                    worker.state = "stopped";
                    this.emit({ event: "worker_updated", swarmId: this.swarmId, worker: this.workerSnapshot(worker) });
                    if (result.stopped.all && (this.state === "running" || this.state === "paused"))
                        this.stopWorkers(result.stopped.reason);
                    return;
                }
                if (result.currentTask !== undefined)
                    worker.currentTask = result.currentTask;
                if (result.appendedHistory?.length) {
                    for (const msg of result.appendedHistory)
                        worker.history.push(structuredClone(msg));
                } else if (result.replyText) {
                    worker.history.push({ author: "assistant", parts: [{ type: "text", text: result.replyText }] });
                }
                if (worker.state === "working") {
                    worker.state = this.state === "stopped" ? "stopped" : "waiting";
                    this.emit({ event: "worker_updated", swarmId: this.swarmId, worker: this.workerSnapshot(worker) });
                }
                if (result.replyText && (this.state === "running" || this.state === "paused") && worker.state !== "killed") {
                    this.post({
                        from: worker.name,
                        channel: result.postChannel ?? worker.channels[0],
                        to: result.postTo,
                        body: result.replyText,
                    });
                }
                if (worker.pendingWake && worker.state === "waiting" && !this.budgetExceeded) {
                    if (this.state === "running") {
                        worker.pendingWake = false;
                        this.wakeWorker(worker);
                    } else if (this.state === "paused") {
                        this.queuePausedWake(worker);
                    }
                }
            })
            .catch((error: unknown) => {
                if (worker.abort !== controller)
                    return;
                worker.abort = undefined;
                if (worker.state === "working") {
                    worker.state = controller.signal.aborted ? "stopped" : "waiting";
                    this.emit({ event: "worker_updated", swarmId: this.swarmId, worker: this.workerSnapshot(worker) });
                }
                if (!controller.signal.aborted && this.state === "running") {
                    const msg = error instanceof Error ? error.message : String(error);
                    this.post({
                        from: worker.name,
                        channel: "#general",
                        to: ["coordinator"],
                        body: `@coordinator Worker "${worker.name}" failed: ${msg}`,
                    });
                }
            })
            .finally(() => {
                this.activePromises.delete(runPromise);
                this.drainWakeQueue();
                this.reportWhenIdle();
            });
        this.activePromises.add(runPromise);
    }

    private reportWhenIdle(): void {
        if (this.state === "running" && this.activeWorkingCount() === 0 && this.wakeQueue.length === 0)
            this.report("Every worker is waiting now.");
    }

    private report(status = ""): void {
        const unread = this.board.read({ since: this.coordinatorSeq }).filter((message) => message.from !== "coordinator");
        this.coordinatorSeq = this.board.headSeq;
        if (unread.length === 0)
            return;
        const limit = this.unattendedWakes > kMaxUnattendedWakes
            ? "Workers woke each other too often, so their mentions wake nobody until you post." : "";
        this.reportToCoordinator?.(this.sessionId,
            [`Swarm "${this.title || this.swarmId}":`, status, limit, reportDigest(unread)].filter(Boolean).join("\n"));
    }

    private handleMonitorNudge(nudge: MonitorNudge): void {
        if (this.state !== "running")
            return;
        this.post({
            from: "monitor",
            channel: "#general",
            to: [nudge.target],
            body: `@${nudge.target} [stall-monitor] ${nudge.reason}`,
        });
    }

    private workerSnapshot(worker: WorkerRecord): WorkerSnapshot {
        return {
            name: worker.name,
            role: worker.role,
            spawnedBy: worker.spawnedBy,
            model: { ...worker.model },
            mode: worker.mode,
            state: worker.state,
            scope: structuredClone(worker.scope),
            scopeLabel: scopeLabel(worker.scope),
            channels: [...worker.channels],
            tokens: { ...worker.tokens },
            readSeq: worker.readSeq,
            lastPostSeq: worker.lastPostSeq,
            ...(worker.currentTask ? { currentTask: worker.currentTask } : {}),
            historyLength: worker.history.length,
        };
    }

    private emit(event: SwarmEvent): void {
        this.onEvent?.(event);
    }
}

/** Manages active swarms keyed by swarmId / coordinator sessionId. */
export class SwarmManager {
    private readonly bySwarmId = new Map<string, SwarmRuntime>();
    private readonly bySessionId = new Map<string, SwarmRuntime>();

    constructor(
        private readonly defaults: {
            onEvent?: (event: SwarmEvent) => void;
            cancelMcpTasks?: () => void;
            runWorkerTurn?: WorkerTurnRunner;
            onQueued?: (sessionId: string, swarmId: string, queued: QueuedWorker[]) => void;
            reportToCoordinator?: (sessionId: string, text: string) => void;
            clock?: SwarmClock;
            maxActiveWorkers?: number;
        } = {},
    ) {}

    getOrCreate(options: Omit<SwarmRuntimeOptions, "onEvent" | "cancelMcpTasks"> & {
        onEvent?: (event: SwarmEvent) => void;
        cancelMcpTasks?: () => void;
    }): SwarmRuntime {
        const existing = this.bySessionId.get(options.sessionId);
        if (existing && existing.runState !== "stopped" && existing.runState !== "done")
            return existing;
        const runtime = new SwarmRuntime({
            clock: this.defaults.clock,
            maxActiveWorkers: this.defaults.maxActiveWorkers,
            runWorkerTurn: this.defaults.runWorkerTurn,
            onQueued: this.defaults.onQueued,
            reportToCoordinator: this.defaults.reportToCoordinator,
            ...options,
            onEvent: (event) => {
                options.onEvent?.(event);
                this.defaults.onEvent?.(event);
            },
            cancelMcpTasks: () => {
                options.cancelMcpTasks?.();
                this.defaults.cancelMcpTasks?.();
            },
        });
        this.bySwarmId.set(runtime.swarmId, runtime);
        this.bySessionId.set(runtime.sessionId, runtime);
        return runtime;
    }

    get(swarmId: string): SwarmRuntime | undefined {
        return this.bySwarmId.get(swarmId);
    }

    forSession(sessionId: string): SwarmRuntime | undefined {
        return this.bySessionId.get(sessionId);
    }

    discard(sessionId: string): void {
        for (const [swarmId, swarm] of this.bySwarmId) {
            if (swarm.sessionId !== sessionId)
                continue;
            if (swarm.runState === "running" || swarm.runState === "paused")
                swarm.stopWorkers("Thread deleted");
            this.bySwarmId.delete(swarmId);
        }
        this.bySessionId.delete(sessionId);
    }

    stopAll(reason = "Emergency stop"): void {
        for (const swarm of this.bySwarmId.values()) {
            if (swarm.runState === "running" || swarm.runState === "paused")
                swarm.stopAll(reason);
        }
        this.defaults.cancelMcpTasks?.();
    }

    listSnapshots(): SwarmSnapshot[] {
        return [...this.bySwarmId.values()].map((s) => s.snapshot());
    }
}
