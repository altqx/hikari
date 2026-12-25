import {
    type BoardMessage,
    type QaArtifactKind,
    type QaTimelineEntry,
    type SwarmGoal,
    type SwarmGroup,
    type SwarmPlan,
    type SwarmTaskItem,
    normalizeChannel,
} from "./types";

const kMentionPattern = /(?:^|[\s([{"',;!?])@([a-z0-9][a-z0-9_-]{0,23})(?=$|[\s)\]}"',;!?]|\.(?:$|[\s)\]}"',;!?]))/gi;
const kArtifactLine = /^\s*(Screenshot|Clip)\s*:\s*([^|\r\n]+?)(?:\s*\|\s*(.+))?\s*$/i;
const kTimestampPattern = /@(?:(\d+):)?(\d{1,2}):(\d{2})(?:[.,](\d{1,3}))?/;
const kLineIdPattern = /\bL(\d+)\b/;

export function extractMentions(body: string, extraTo: readonly string[] = []): string[] {
    const found = new Set<string>();
    for (const raw of extraTo) {
        const cleaned = raw.trim().replace(/^@/, "").toLowerCase();
        if (cleaned)
            found.add(cleaned);
    }
    kMentionPattern.lastIndex = 0;
    let match: RegExpExecArray | null;
    while ((match = kMentionPattern.exec(body)) !== null) {
        const token = match[1]?.toLowerCase();
        if (token && !/^\d+$/.test(token))
            found.add(token);
    }
    return [...found];
}

function parseTimestampMs(text: string): number {
    const m = kTimestampPattern.exec(text);
    if (!m)
        return 0;
    const hours = m[1] ? Number.parseInt(m[1], 10) : 0;
    const minutes = Number.parseInt(m[2]!, 10);
    const seconds = Number.parseInt(m[3]!, 10);
    const frac = m[4] ? Number.parseInt(m[4].padEnd(3, "0"), 10) : 0;
    return ((hours * 60 + minutes) * 60 + seconds) * 1000 + frac;
}

export function parseQaArtifacts(seq: number, worker: string, body: string): QaTimelineEntry[] {
    const entries: QaTimelineEntry[] = [];
    let artifactIndex = 0;
    for (const line of body.split(/\r?\n/)) {
        const match = kArtifactLine.exec(line);
        if (!match)
            continue;
        const kind: QaArtifactKind = match[1]!.toLowerCase() === "clip" ? "clip" : "screenshot";
        const uri = match[2]!.trim();
        const caption = (match[3] ?? "").trim();
        const lineMatch = kLineIdPattern.exec(caption);
        entries.push({
            seq,
            artifactIndex: artifactIndex++,
            worker,
            kind,
            uri,
            timestampMs: parseTimestampMs(caption),
            ...(lineMatch ? { lineId: Number.parseInt(lineMatch[1]!, 10) } : {}),
            caption,
            status: "pending",
        });
    }
    return entries;
}

export interface BoardPostInput {
    from: string;
    channel?: string;
    to?: string[];
    body: string;
    timestampMs: number;
}

export interface BoardPostResult {
    message: BoardMessage;
    artifacts: QaTimelineEntry[];
}

export interface BoardReadFilter {
    since?: number;
    channel?: string;
    channels?: readonly string[];
    limit?: number;
}

export interface PlanUpdatePatch {
    goal?: SwarmGoal;
    groups?: SwarmGroup[];
    tasks?: SwarmTaskItem[];
}

/** Monotonic `#seq` shared message board and `plan.json` work-item matrix for one swarm. */
export class SharedBoard {
    private nextSeq = 1;
    private readonly messages: BoardMessage[] = [];
    private plan?: SwarmPlan;

    get headSeq(): number {
        return this.nextSeq - 1;
    }

    get currentPlan(): SwarmPlan | undefined {
        return this.plan ? structuredClone(this.plan) : undefined;
    }

    post(input: BoardPostInput): BoardPostResult {
        const channel = normalizeChannel(input.channel);
        const mentions = extractMentions(input.body, input.to);
        const seq = this.nextSeq++;
        const artifacts = parseQaArtifacts(seq, input.from, input.body);
        const message: BoardMessage = {
            seq,
            timestampMs: input.timestampMs,
            from: input.from,
            channel,
            mentions,
            body: input.body,
            ...(artifacts.length > 0 ? { artifactSeqs: artifacts.map((a) => a.seq) } : {}),
        };
        this.messages.push(message);
        return { message: structuredClone(message), artifacts };
    }

    read(filter: BoardReadFilter = {}): BoardMessage[] {
        const since = filter.since ?? 0;
        const singleChannel = filter.channel ? normalizeChannel(filter.channel) : undefined;
        const allowedSet = filter.channels
            ? new Set(filter.channels.map((ch) => normalizeChannel(ch)))
            : undefined;
        const out = this.messages.filter((msg) => {
            if (msg.seq <= since)
                return false;
            if (singleChannel && msg.channel !== singleChannel)
                return false;
            if (allowedSet && !allowedSet.has(msg.channel))
                return false;
            return true;
        });
        const sliced = filter.limit !== undefined && filter.limit >= 0 ? out.slice(0, filter.limit) : out;
        return sliced.map((msg) => structuredClone(msg));
    }

    allMessages(): BoardMessage[] {
        return this.messages.map((msg) => structuredClone(msg));
    }

    updatePlan(patch: PlanUpdatePatch): SwarmPlan {
        const goal: SwarmGoal = patch.goal ?? this.plan?.goal ?? { title: "", line: "" };
        const groups = patch.groups
            ? patch.groups.map((g) => ({ ...g, taskIds: [...g.taskIds] }))
            : this.plan?.groups.map((g) => ({ ...g, taskIds: [...g.taskIds] })) ?? [];
        const tasks = patch.tasks
            ? patch.tasks.map((t) => ({ ...t }))
            : this.plan?.tasks.map((t) => ({ ...t })) ?? [];
        this.plan = { goal: { ...goal }, groups, tasks };
        return structuredClone(this.plan);
    }

    toPlanJson(): string {
        return JSON.stringify(this.plan ?? { goal: { title: "", line: "" }, groups: [], tasks: [] }, null, 2);
    }

    loadPlanJson(raw: string): SwarmPlan {
        const parsed = JSON.parse(raw) as Partial<SwarmPlan>;
        return this.updatePlan({
            goal: parsed.goal && typeof parsed.goal.title === "string" && typeof parsed.goal.line === "string"
                ? parsed.goal
                : { title: "", line: "" },
            groups: Array.isArray(parsed.groups) ? parsed.groups : [],
            tasks: Array.isArray(parsed.tasks) ? parsed.tasks : [],
        });
    }
}
