import type { AgentModeId, SessionModel } from "../protocol";
import type { Finding } from "../translate/audit";
import { policyOf, type GlossaryTerm, type ProjectReference } from "../translate/honya";
import type { AddWorkerSpec, SwarmRuntime } from "./runtime";
import {
    scopesOverlap,
    type HonyaBibleEntry,
    type HonyaLiveSnapshot,
    type HonyaTermPolicy,
    type LineFieldName,
    type SwarmGroup,
    type SwarmPlan,
    type SwarmScope,
    type SwarmTaskItem,
    type WorkerSnapshot,
} from "./types";

export type EpisodeRoleId =
    | "coordinator"
    | "glossary-bible"
    | "honya-translator"
    | "tlc-editor"
    | "typesetter"
    | "karaoke-kfx"
    | "qc-verifier"
    | "muxer"
    | "monitor";

export type EpisodeWorkGroupId = "translation" | "tlc" | "typesetting" | "timing" | "qc" | "mux";

export interface EpisodeModelProfile {
    coordinator: SessionModel;
    glossaryBible: SessionModel;
    translator: SessionModel;
    tlcEditor: SessionModel;
    typesetter: SessionModel;
    karaokeKfx: SessionModel;
    qcVerifier: SessionModel;
    muxer: SessionModel;
    monitor: SessionModel;
}

export const kRecommendedEpisodeModels: Readonly<EpisodeModelProfile> = {
    coordinator: { providerId: "anthropic", model: "claude-sonnet-4-6" },
    glossaryBible: { providerId: "anthropic", model: "claude-sonnet-4-6" },
    translator: { providerId: "anthropic", model: "claude-sonnet-4-6" },
    tlcEditor: { providerId: "anthropic", model: "claude-opus-4-6" },
    typesetter: { providerId: "openai", model: "gpt-6.3-astra" },
    karaokeKfx: { providerId: "anthropic", model: "claude-sonnet-4-6" },
    qcVerifier: { providerId: "openai", model: "gpt-6.3-astra" },
    muxer: { providerId: "gemini", model: "gemini-3.8-flash" },
    monitor: { providerId: "gemini", model: "gemini-3.8-flash" },
};

export interface EpisodeActShard {
    id: string;
    title: string;
    lineRange: [number, number];
}

export interface EpisodeSignShard {
    id: string;
    title: string;
    blocks?: string[];
    allowedStyles?: string[];
    timeRange?: [number, number];
}

export interface EpisodeKaraokeShard {
    title?: string;
    blocks?: string[];
    allowedStyles?: string[];
    timeRange?: [number, number];
}

export interface EpisodeSwarmConfig {
    episodeTitle: string;
    goalLine?: string;
    document: number;
    projectDir: string;
    translationMode?: boolean;
    acts: EpisodeActShard[];
    signs?: EpisodeSignShard[];
    karaoke?: EpisodeKaraokeShard;
    muxOutputs?: string[];
    includeTlc?: boolean;
    includeMonitor?: boolean;
    mode?: AgentModeId;
    models?: Partial<EpisodeModelProfile>;
}

export interface EpisodeSwarmBlueprint {
    title: string;
    plan: SwarmPlan;
    models: EpisodeModelProfile;
    glossaryWorker: AddWorkerSpec;
    translatorWorkers: AddWorkerSpec[];
    tlcWorker?: AddWorkerSpec;
    typesetterWorkers: AddWorkerSpec[];
    karaokeWorker?: AddWorkerSpec;
    qcWorker: AddWorkerSpec;
    muxWorker?: AddWorkerSpec;
    monitorWorker?: AddWorkerSpec;
    /** Stage 1+2+QC+Mux workers whose scopes are pairwise disjoint and safe to register together. */
    initialWorkers: AddWorkerSpec[];
}

export const kHonyaProjectFiles = ["PROJECT.md", "GLOSSARY.md", "CHARACTERS.md", "STYLE.md"] as const;

function resolveModels(overrides?: Partial<EpisodeModelProfile>): EpisodeModelProfile {
    return {
        coordinator: { ...(overrides?.coordinator ?? kRecommendedEpisodeModels.coordinator) },
        glossaryBible: { ...(overrides?.glossaryBible ?? kRecommendedEpisodeModels.glossaryBible) },
        translator: { ...(overrides?.translator ?? kRecommendedEpisodeModels.translator) },
        tlcEditor: { ...(overrides?.tlcEditor ?? kRecommendedEpisodeModels.tlcEditor) },
        typesetter: { ...(overrides?.typesetter ?? kRecommendedEpisodeModels.typesetter) },
        karaokeKfx: { ...(overrides?.karaokeKfx ?? kRecommendedEpisodeModels.karaokeKfx) },
        qcVerifier: { ...(overrides?.qcVerifier ?? kRecommendedEpisodeModels.qcVerifier) },
        muxer: { ...(overrides?.muxer ?? kRecommendedEpisodeModels.muxer) },
        monitor: { ...(overrides?.monitor ?? kRecommendedEpisodeModels.monitor) },
    };
}

function validateLineRange(range: [number, number], label: string): [number, number] {
    const [start, end] = range;
    if (!Number.isInteger(start) || !Number.isInteger(end) || start < 1 || start > end)
        throw new Error(`Invalid lineRange [${start}, ${end}] for ${label}; expected positive integers with start <= end.`);
    return [start, end];
}

function validateTimeRange(range: [number, number], label: string): [number, number] {
    const [start, end] = range;
    if (!Number.isInteger(start) || !Number.isInteger(end) || start < 0 || start >= end)
        throw new Error(`Invalid timeRange [${start}, ${end}] for ${label}; expected non-negative integers with start < end.`);
    return [start, end];
}

function validateNonEmptyStrings(values: readonly string[], label: string): string[] {
    const cleaned: string[] = [];
    for (const raw of values) {
        if (typeof raw !== "string" || raw.trim().length === 0)
            throw new Error(`Invalid empty entry in ${label}; expected non-empty strings.`);
        cleaned.push(raw.trim());
    }
    return cleaned;
}

function validateUniqueId(raw: string, seen: Set<string>, kind: string): string {
    if (typeof raw !== "string" || raw.trim().length === 0)
        throw new Error(`Episode swarm ${kind} requires a non-empty id.`);
    const id = raw.trim();
    if (seen.has(id))
        throw new Error(`Duplicate episode swarm ${kind} id "${id}".`);
    seen.add(id);
    return id;
}

function nonNegativeInt(value: unknown, fallback = 0): number {
    return typeof value === "number" && Number.isFinite(value) && value >= 0 ? Math.floor(value) : fallback;
}

function assertDisjointScopes(specs: readonly AddWorkerSpec[]): void {
    for (let i = 0; i < specs.length; i++) {
        const a = specs[i]!;
        const scopeA = a.scope ?? { kind: "readOnly" as const };
        for (let j = i + 1; j < specs.length; j++) {
            const b = specs[j]!;
            const scopeB = b.scope ?? { kind: "readOnly" as const };
            if (scopesOverlap(scopeA, scopeB)) {
                throw new Error(`Episode swarm scope overlap between "${a.name}" and "${b.name}".`);
            }
        }
    }
}

/**
 * Builds a validated, non-overlapping `$swarm` blueprint for full-episode Honya translation,
 * TLC, `.hss`/node-effects typesetting, OP/ED karaoke, burned-clip QC, and MKV muxing.
 */
export function buildEpisodeSwarmBlueprint(config: EpisodeSwarmConfig): EpisodeSwarmBlueprint {
    const title = config.episodeTitle.trim();
    if (!title)
        throw new Error("Episode swarm requires a non-empty episodeTitle.");
    if (!Number.isInteger(config.document) || config.document < 1)
        throw new Error("Episode swarm requires a positive integer document id.");
    if (!config.projectDir.trim())
        throw new Error("Episode swarm requires a non-empty projectDir.");
    if (config.acts.length === 0)
        throw new Error("Episode swarm requires at least one act shard.");

    const models = resolveModels(config.models);
    const fields: LineFieldName[] = config.translationMode ? ["translation", "unconfirmed"] : ["text"];
    const modeOpt = config.mode ? { mode: config.mode } : {};

    const glossaryWorker: AddWorkerSpec = {
        name: "glossary-bible",
        role: "glossary-bible",
        model: models.glossaryBible,
        ...modeOpt,
        channels: ["#general", "#bible", "#translation"],
        scope: {
            kind: "honyaFiles",
            projectDir: config.projectDir,
            allowedPaths: [...kHonyaProjectFiles],
        },
        currentTask: "Lock Honya glossary, character bible, and style guide",
        brief: "Read Honya PROJECT.md, GLOSSARY.md, CHARACTERS.md, and STYLE.md, lock recurring terms and "
            + "character voices, resolve conflicts, sync HonyaLiveSnapshot, and post the lock summary on #bible.",
        wake: false,
    };

    const seenActIds = new Set<string>();
    const normalizedActs = config.acts.map((act) => {
        const id = validateUniqueId(act.id, seenActIds, "act");
        const range = validateLineRange(act.lineRange, id);
        return { id, title: act.title, lineRange: range };
    });

    const translatorWorkers: AddWorkerSpec[] = normalizedActs.map((act, index) => {
        const range = act.lineRange;
        const name = `honya-translator-${index + 1}`;
        return {
            name,
            role: "honya-translator",
            model: models.translator,
            ...modeOpt,
            channels: ["#general", "#translation", "#bible"],
            scope: {
                kind: "lineField",
                document: config.document,
                lineRange: range,
                fields: [...fields],
            },
            currentTask: act.title,
            brief: `Translate ${act.title} (lines ${range[0]}..${range[1]}) following the locked Honya glossary and `
                + "character bible. Preserve every ASS override block / ⟦n⟧ marker, pass auditLine before committing, "
                + "and escalate new recurring terms to @glossary-bible on #bible.",
            wake: false,
        };
    });

    const minLine = Math.min(...normalizedActs.map((a) => a.lineRange[0]));
    const maxLine = Math.max(...normalizedActs.map((a) => a.lineRange[1]));
    const tlcFields: LineFieldName[] = config.translationMode
        ? ["translation", "unconfirmed"]
        : ["text", "unconfirmed"];
    const tlcWorker: AddWorkerSpec | undefined = config.includeTlc === false
        ? undefined
        : {
            name: "tlc-editor",
            role: "tlc-editor",
            model: models.tlcEditor,
            ...modeOpt,
            channels: ["#general", "#translation", "#bible"],
            scope: {
                kind: "lineField",
                document: config.document,
                lineRange: [minLine, maxLine],
                fields: tlcFields,
            },
            currentTask: "Whole-episode TLC coherence and CPS polish",
            brief: `Run whole-episode TLC over lines ${minLine}..${maxLine} once translator shards retire. `
                + "Unify voice, honorifics, and CPS while preserving timing, override tags, and every locked Honya term.",
            wake: false,
        };

    const seenSignIds = new Set<string>();
    const normalizedSigns = (config.signs ?? []).map((sign) => {
        const id = validateUniqueId(sign.id, seenSignIds, "sign");
        const blocks = sign.blocks !== undefined ? validateNonEmptyStrings(sign.blocks, `sign "${id}" blocks`) : undefined;
        const allowedStyles = sign.allowedStyles !== undefined
            ? validateNonEmptyStrings(sign.allowedStyles, `sign "${id}" allowedStyles`)
            : undefined;
        const timeRange = sign.timeRange !== undefined
            ? validateTimeRange(sign.timeRange, `sign "${id}"`)
            : undefined;
        return { id, title: sign.title, blocks, allowedStyles, timeRange };
    });

    const typesetterWorkers: AddWorkerSpec[] = normalizedSigns.map((sign, index) => {
        const name = `typesetter-${index + 1}`;
        const scope: Extract<SwarmScope, { kind: "signBlock" }> = {
            kind: "signBlock",
            document: config.document,
            ...(sign.blocks?.length ? { blocks: sign.blocks } : {}),
            ...(sign.allowedStyles?.length ? { allowedStyles: sign.allowedStyles } : {}),
            ...(sign.timeRange ? { timeRange: sign.timeRange } : {}),
            mayInsert: true,
            mayEditOwnLines: true,
        };
        return {
            name,
            role: "typesetter",
            model: models.typesetter,
            ...modeOpt,
            channels: ["#general", "#typesetting", "#bible", "#qa"],
            scope,
            currentTask: sign.title,
            brief: `Typeset ${sign.title} using .hss (hss_check/hss_patch), typeset_* geometry solvers, `
                + "node-effects (including textures.image when appropriate), and motion tracking. Match #bible terms, "
                + "never touch dialogue lines, and post Screenshot:/Clip: artifacts to #qa mentioning @qc-verifier.",
            wake: false,
        };
    });

    const karaokeWorker: AddWorkerSpec | undefined = config.karaoke
        ? (() => {
            const blocks = config.karaoke.blocks !== undefined
                ? validateNonEmptyStrings(config.karaoke.blocks, "karaoke blocks")
                : undefined;
            const allowedStyles = config.karaoke.allowedStyles !== undefined
                ? validateNonEmptyStrings(config.karaoke.allowedStyles, "karaoke allowedStyles")
                : undefined;
            const timeRange = config.karaoke.timeRange !== undefined
                ? validateTimeRange(config.karaoke.timeRange, "karaoke")
                : undefined;
            return {
                name: "karaoke-kfx",
                role: "karaoke-kfx",
                model: models.karaokeKfx,
                ...modeOpt,
                channels: ["#general", "#typesetting", "#qa"],
                scope: {
                    kind: "signBlock",
                    document: config.document,
                    ...(blocks?.length ? { blocks } : {}),
                    ...(allowedStyles?.length ? { allowedStyles } : {}),
                    ...(timeRange ? { timeRange } : {}),
                    mayInsert: true,
                    mayEditOwnLines: true,
                },
                currentTask: config.karaoke.title ?? "OP/ED karaoke timing and styling",
                brief: "Time OP/ED syllables with karaoke_* tools and author [karaoke]/[template]/[graph] effects. "
                    + "Post mid-syllable Screenshot: and chorus Clip: artifacts to #qa mentioning @qc-verifier.",
                wake: false,
            };
        })()
        : undefined;

    const qcWorker: AddWorkerSpec = {
        name: "qc-verifier",
        role: "qc-verifier",
        model: models.qcVerifier,
        ...modeOpt,
        channels: ["#general", "#qa", "#typesetting", "#translation"],
        scope: { kind: "readOnly" },
        currentTask: "Visual & technical QA (video_frame + media_burn_clip)",
        brief: "Read-only QA: inspect problems_list, typeset_check, karaoke_check, video_frame, and media_burn_clip "
            + "(native video+audio on Astra/Gemini, filmstrip fallback on Claude). Post Screenshot: and Clip: "
            + "artifacts to #qa and @mention the owning worker on any defect.",
        wake: false,
    };

    const muxOutputs = config.muxOutputs !== undefined
        ? validateNonEmptyStrings(config.muxOutputs, "muxOutputs")
        : undefined;
    const muxWorker: AddWorkerSpec | undefined = muxOutputs && muxOutputs.length > 0
        ? {
            name: "muxer",
            role: "muxer",
            model: models.muxer,
            ...modeOpt,
            channels: ["#general", "#mux", "#qa"],
            scope: {
                kind: "muxOutput",
                outputPaths: muxOutputs,
            },
            currentTask: "Font audit and verified MKV mux",
            brief: "After QC approval and clean Honya audit, run read-only fonts_audit, fonts_check_coverage, and "
                + "mux_plan (escalate to @coordinator if standalone workspace fonts_collect is needed), then run "
                + "mux_cut/mux_run on granted outputs and verify tracks/fonts for @coordinator.",
            wake: false,
        }
        : undefined;

    const monitorWorker: AddWorkerSpec | undefined = config.includeMonitor === false
        ? undefined
        : {
            name: "monitor",
            role: "monitor",
            model: models.monitor,
            ...modeOpt,
            channels: ["#general", "#bible", "#translation", "#typesetting", "#qa", "#mux"],
            scope: { kind: "readOnly" },
            currentTask: "Detect idle stalls without spam",
            brief: "Read-only stall monitor: wake on timer, stay silent while any worker is working, and nudge "
                + "the single member blocking progress when all workers wait with unanswered mentions or open tasks.",
            wake: false,
        };

    const initialWorkers: AddWorkerSpec[] = [
        glossaryWorker,
        ...translatorWorkers,
        ...typesetterWorkers,
        ...(karaokeWorker ? [karaokeWorker] : []),
        qcWorker,
        ...(muxWorker ? [muxWorker] : []),
        ...(monitorWorker ? [monitorWorker] : []),
    ];
    assertDisjointScopes(initialWorkers);

    const tasks: SwarmTaskItem[] = [];
    const groupTaskIds: Record<EpisodeWorkGroupId, string[]> = {
        translation: [],
        tlc: [],
        typesetting: [],
        timing: [],
        qc: [],
        mux: [],
    };

    const pushTask = (groupId: EpisodeWorkGroupId, task: Omit<SwarmTaskItem, "groupId">) => {
        groupTaskIds[groupId].push(task.id);
        tasks.push({ ...task, groupId });
    };

    pushTask("translation", {
        id: "glossary-lock",
        title: "Lock Honya glossary, character bible & style",
        status: "pending",
        owner: "glossary-bible",
    });
    for (let i = 0; i < normalizedActs.length; i++) {
        const act = normalizedActs[i]!;
        pushTask("translation", {
            id: `tl-${act.id}`,
            title: `Translate ${act.title} (L${act.lineRange[0]}..${act.lineRange[1]})`,
            status: "pending",
            owner: `honya-translator-${i + 1}`,
        });
    }

    if (tlcWorker) {
        pushTask("tlc", {
            id: "tlc-pass",
            title: "Whole-episode TLC & CPS polish",
            status: "pending",
            owner: "tlc-editor",
        });
    }

    for (let i = 0; i < normalizedSigns.length; i++) {
        const sign = normalizedSigns[i]!;
        pushTask("typesetting", {
            id: `ts-${sign.id}`,
            title: `Typeset ${sign.title}`,
            status: "pending",
            owner: `typesetter-${i + 1}`,
        });
    }
    if (karaokeWorker) {
        pushTask("typesetting", {
            id: "karaoke-kfx",
            title: config.karaoke?.title ?? "OP/ED karaoke styling & templates",
            status: "pending",
            owner: "karaoke-kfx",
        });
    }

    pushTask("timing", {
        id: "timing-verify",
        title: "Keyframe snap, overlap & lead timing check",
        status: "pending",
        owner: "qc-verifier",
    });

    pushTask("qc", {
        id: "visual-qc",
        title: "Burned-clip visual QA & technical audit",
        status: "pending",
        owner: "qc-verifier",
    });

    pushTask("mux", {
        id: "font-mux-plan",
        title: "Font audit & MKV mux plan",
        status: "pending",
        owner: muxWorker ? "muxer" : "coordinator",
    });

    const groups: SwarmGroup[] = [
        { id: "translation", title: "Translation", status: "pending", taskIds: groupTaskIds.translation },
        { id: "tlc", title: "TLC", status: "pending", taskIds: groupTaskIds.tlc },
        { id: "typesetting", title: "Typesetting", status: "pending", taskIds: groupTaskIds.typesetting },
        { id: "timing", title: "Timing", status: "pending", taskIds: groupTaskIds.timing },
        { id: "qc", title: "QC", status: "pending", taskIds: groupTaskIds.qc },
        { id: "mux", title: "Mux", status: "pending", taskIds: groupTaskIds.mux },
    ];

    const plan: SwarmPlan = {
        goal: {
            title,
            line: config.goalLine?.trim() || "Honya translation, TLC, typesetting, burned-clip QC & verified MKV mux",
        },
        groups,
        tasks,
    };

    return {
        title,
        plan,
        models,
        glossaryWorker,
        translatorWorkers,
        ...(tlcWorker ? { tlcWorker } : {}),
        typesetterWorkers,
        ...(karaokeWorker ? { karaokeWorker } : {}),
        qcWorker,
        ...(muxWorker ? { muxWorker } : {}),
        ...(monitorWorker ? { monitorWorker } : {}),
        initialWorkers,
    };
}

function mapHonyaPolicy(term: GlossaryTerm): HonyaTermPolicy {
    if (term.do_not_translate === true)
        return "do_not_translate";
    switch (policyOf(term)) {
    case "hard_locked": return "locked";
    case "forbidden": return "forbidden";
    case "preferred":
    case "context_dependent":
    default:
        return "preferred";
    }
}

/** Projects a Honya [`ProjectReference`] and deterministic `auditLine` findings into [`SwarmSnapshot`] data. */
export function honyaLiveSnapshotFromReference(
    reference: ProjectReference,
    options: {
        auditFindings?: readonly Finding[];
        unconfirmedLines?: number;
        conflictTerms?: ReadonlySet<string>;
        proposedBy?: ReadonlyMap<string, string>;
    } = {},
): { entries: HonyaBibleEntry[]; snapshot: HonyaLiveSnapshot } {
    const conflicts = new Set<string>();
    for (const raw of options.conflictTerms ?? []) {
        if (typeof raw === "string" && raw.trim().length > 0)
            conflicts.add(raw.trim());
    }
    const proposedByMap = new Map<string, string>();
    for (const [k, v] of options.proposedBy ?? []) {
        if (typeof k === "string" && k.trim().length > 0 && typeof v === "string" && v.trim().length > 0)
            proposedByMap.set(k.trim(), v.trim());
    }

    const deduped = new Map<string, HonyaBibleEntry>();
    for (const term of reference.terms) {
        if (typeof term.jp_term !== "string")
            continue;
        const key = term.jp_term.trim();
        if (!key)
            continue;
        const translation = typeof term.translated_term === "string" ? term.translated_term : "";
        const policy = mapHonyaPolicy(term);
        const conflict = conflicts.has(key);
        const notes = [term.context_rule, term.gloss]
            .filter((v): v is string => typeof v === "string" && v.trim().length > 0)
            .map((v) => v.trim())
            .join(" · ");
        const proposedBy = proposedByMap.get(key);
        deduped.set(key, {
            term: key,
            translation,
            policy,
            ...(notes ? { notes } : {}),
            ...(proposedBy ? { proposedBy } : {}),
            conflict,
        });
    }

    const entries = [...deduped.values()];
    const lockedTerms = entries.filter((e) => e.policy === "locked" || e.policy === "do_not_translate").length;
    const conflictCount = entries.filter((e) => e.conflict).length;
    const auditFindings = options.auditFindings?.length ?? 0;
    const unconfirmedLines = nonNegativeInt(options.unconfirmedLines, 0);
    return {
        entries,
        snapshot: {
            glossaryTerms: entries.length,
            lockedTerms,
            characters: reference.characters.length,
            conflictCount,
            unconfirmedLines,
            auditFindings,
            auditClean: auditFindings === 0 && conflictCount === 0,
        },
    };
}

/** Applies an [`EpisodeSwarmBlueprint`] to a [`SwarmRuntime`] (title, `plan.json` groups, and initial non-overlapping roster). */
export function initializeEpisodeSwarm(
    runtime: SwarmRuntime,
    blueprint: EpisodeSwarmBlueprint,
    options: { wakeGlossary?: boolean } = {},
): WorkerSnapshot[] {
    runtime.setTitle(blueprint.title, blueprint.plan.goal);
    runtime.updatePlan(blueprint.plan);
    const created: WorkerSnapshot[] = [];
    for (const spec of blueprint.initialWorkers) {
        const shouldWake = spec.name === "glossary-bible" && options.wakeGlossary === true;
        const added = runtime.addWorkers({ ...spec, wake: shouldWake });
        created.push(...added);
    }
    return created;
}
