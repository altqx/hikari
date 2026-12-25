import {
    type SwarmClock,
    type SwarmSnapshot,
    type SwarmTimerHandle,
    defaultSwarmClock,
} from "./types";

export interface SwarmMonitorOptions {
    intervalMs?: number;
    stallThresholdMs?: number;
    clock?: SwarmClock;
}

export interface MonitorNudge {
    target: string;
    reason: string;
    headSeq: number;
}

const kDefaultIntervalMs = 180_000;
const kDefaultStallThresholdMs = 180_000;

/**
 * Deterministic stall monitor: wakes on an injectable clock, inspects whether all live workers are parked
 * while unanswered `@mention`s or open tasks remain, and nudges the single member who can unstick the swarm.
 */
export class SwarmMonitor {
    private readonly intervalMs: number;
    private readonly stallThresholdMs: number;
    private readonly clock: SwarmClock;
    private timer?: SwarmTimerHandle;
    private active = false;
    private lastActivityMs: number;
    private lastSeenSeq = 0;
    private lastNudgedSeq = -1;

    constructor(
        private readonly getSnapshot: () => SwarmSnapshot,
        private readonly onNudge: (nudge: MonitorNudge) => void,
        options: SwarmMonitorOptions = {},
    ) {
        this.intervalMs = options.intervalMs ?? kDefaultIntervalMs;
        this.stallThresholdMs = options.stallThresholdMs ?? kDefaultStallThresholdMs;
        this.clock = options.clock ?? defaultSwarmClock();
        this.lastActivityMs = this.clock.now();
    }

    get running(): boolean {
        return this.active;
    }

    start(): void {
        if (this.active)
            return;
        this.active = true;
        this.lastActivityMs = this.clock.now();
        this.scheduleNext();
    }

    stop(): void {
        this.active = false;
        this.timer?.cancel();
        this.timer = undefined;
    }

    noteActivity(headSeq: number): void {
        this.lastSeenSeq = headSeq;
        this.lastActivityMs = this.clock.now();
    }

    tick(): MonitorNudge | undefined {
        const snap = this.getSnapshot();
        if (snap.state !== "running") {
            this.stop();
            return undefined;
        }
        if (snap.boardHeadSeq !== this.lastSeenSeq) {
            this.lastSeenSeq = snap.boardHeadSeq;
            this.lastActivityMs = this.clock.now();
            return undefined;
        }
        const liveWorkers = snap.workers.filter((w) => w.state !== "killed");
        if (liveWorkers.some((w) => w.state === "working")) {
            this.lastActivityMs = this.clock.now();
            return undefined;
        }
        const idleForMs = this.clock.now() - this.lastActivityMs;
        if (idleForMs < this.stallThresholdMs || this.lastNudgedSeq === snap.boardHeadSeq)
            return undefined;

        const target = this.pickStalledTarget(snap);
        if (!target)
            return undefined;
        this.lastNudgedSeq = snap.boardHeadSeq;
        const nudge: MonitorNudge = {
            target: target.name,
            reason: target.reason,
            headSeq: snap.boardHeadSeq,
        };
        this.onNudge(nudge);
        return nudge;
    }

    private pickStalledTarget(snap: SwarmSnapshot): { name: string; reason: string } | undefined {
        for (const worker of snap.workers) {
            if (worker.state === "killed")
                continue;
            const unreadMention = snap.board.find(
                (msg) =>
                    msg.seq > worker.readSeq
                    && msg.from !== worker.name
                    && (msg.mentions.includes(worker.name) || msg.mentions.includes("all")),
            );
            if (unreadMention) {
                return {
                    name: worker.name,
                    reason: `Unanswered mention at #${unreadMention.seq} while all workers are parked.`,
                };
            }
        }
        const openTask = snap.plan?.tasks.find((t) => t.status === "in_progress" || t.status === "pending");
        if (openTask) {
            if (openTask.owner) {
                const owner = snap.workers.find((w) => w.name === openTask.owner && w.state !== "killed");
                if (owner) {
                    return {
                        name: owner.name,
                        reason: `Task "${openTask.title}" (${openTask.status}) has no active progress.`,
                    };
                }
            }
            return {
                name: "coordinator",
                reason: `Open task "${openTask.title}" (${openTask.status}) needs dispatch or completion.`,
            };
        }
        return undefined;
    }

    private scheduleNext(): void {
        if (!this.active)
            return;
        this.timer?.cancel();
        this.timer = this.clock.schedule(() => {
            if (!this.active)
                return;
            this.tick();
            if (this.active)
                this.scheduleNext();
        }, this.intervalMs);
    }
}
