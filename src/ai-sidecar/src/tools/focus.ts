import type { UiFocusHint } from "../protocol";
import type { OperationName } from "./api.gen";

/** Minimum interval between emitted `_hikari/ui.focus` notifications (4 Hz ceiling). */
export const kFocusMinIntervalMs = 250;

const kMaxHighlightLines = 32;
const kMaxSafeI32 = 0x7fff_ffff;

function isObject(value: unknown): value is Record<string, unknown> {
    return typeof value === "object" && value !== null && !Array.isArray(value);
}

function safeTimeMs(value: unknown): number | undefined {
    if (typeof value !== "number" || !Number.isFinite(value))
        return undefined;
    const rounded = Math.round(value);
    return Number.isSafeInteger(rounded) && rounded >= 0 && rounded <= kMaxSafeI32 ? rounded : undefined;
}

function safeNonNegativeInt(value: unknown): number | undefined {
    return typeof value === "number" && Number.isSafeInteger(value) && value >= 0 ? value : undefined;
}

function nonEmptyString(value: unknown): string | undefined {
    return typeof value === "string" && value.length > 0 ? value : undefined;
}

function uniqueInts(values: unknown[]): number[] {
    const out: number[] = [];
    const seen = new Set<number>();
    for (const value of values) {
        const id = safeNonNegativeInt(value);
        if (id !== undefined && !seen.has(id)) {
            seen.add(id);
            out.push(id);
            if (out.length >= kMaxHighlightLines)
                break;
        }
    }
    return out;
}

function withWorker<T extends UiFocusHint>(hint: T, worker?: string): T {
    return worker ? { ...hint, worker } : hint;
}

function linesFromResult(result: unknown): number[] {
    if (!isObject(result) || !Array.isArray(result.lines))
        return [];
    return uniqueInts(result.lines.map((line) => (isObject(line) ? line.id : undefined)));
}

function stripPortSuffix(endpoint: string | undefined): string | undefined {
    if (!endpoint)
        return undefined;
    const dot = endpoint.indexOf(".");
    const node = dot >= 0 ? endpoint.slice(0, dot) : endpoint;
    return node.length > 0 ? node : undefined;
}

function extractNodeIdFromSteps(steps: unknown): string | undefined {
    if (!Array.isArray(steps))
        return undefined;
    for (const step of steps) {
        if (!isObject(step))
            continue;
        const direct = nonEmptyString(step.node) ?? nonEmptyString(step.id) ?? nonEmptyString(step.name);
        if (direct)
            return direct;
        const endpoint = stripPortSuffix(nonEmptyString(step.to) ?? nonEmptyString(step.from));
        if (endpoint)
            return endpoint;
    }
    return undefined;
}

function firstAuditStyleName(result: unknown): string | undefined {
    if (!isObject(result))
        return undefined;
    for (const key of ["missingFamilies", "fauxStyles", "usedFonts"] as const) {
        const list = result[key];
        if (!Array.isArray(list))
            continue;
        for (const entry of list) {
            if (!isObject(entry) || !Array.isArray(entry.styles))
                continue;
            for (const style of entry.styles) {
                const name = nonEmptyString(style);
                if (name)
                    return name;
            }
        }
    }
    return undefined;
}

/** Derives a typed `UiFocusHint` from a completed HA1 tool call, if that tool targets a UI surface. */
export function focusHintFromToolCall(
    operation: OperationName,
    params: Record<string, unknown>,
    result: unknown,
    worker?: string,
): UiFocusHint | undefined {
    const hint = hintOnTarget(operation, params, result, worker);
    const document = safeNonNegativeInt(params.document);
    return hint && document !== undefined ? { ...hint, document } : hint;
}

function hintOnTarget(
    operation: OperationName,
    params: Record<string, unknown>,
    result: unknown,
    worker?: string,
): UiFocusHint | undefined {
    switch (operation) {
    case "video.frame_at_time": {
        const timeMs = safeTimeMs(params.time);
        if (timeMs !== undefined)
            return withWorker({ kind: "seekVideo", timeMs, label: operation }, worker);
        return undefined;
    }
    case "video.time_of_frame": {
        const timeMs = isObject(result) ? safeTimeMs(result.time) : undefined;
        if (timeMs !== undefined)
            return withWorker({ kind: "seekVideo", timeMs, label: operation }, worker);
        return undefined;
    }
    case "video.frame":
    case "video.ink_bounds":
    case "video.colours": {
        const timeMs = safeTimeMs(params.timeMs) ?? safeTimeMs(params.time)
            ?? (isObject(result) ? safeTimeMs(result.timeMs) ?? safeTimeMs(result.time) : undefined);
        const frame = safeNonNegativeInt(isObject(result) ? result.frame : undefined)
            ?? safeNonNegativeInt(params.frame);
        if (timeMs !== undefined) {
            return withWorker({
                kind: "seekVideo",
                timeMs,
                ...(frame !== undefined ? { frame } : {}),
                label: operation,
            }, worker);
        }
        if (frame !== undefined)
            return withWorker({ kind: "seekVideo", timeMs: 0, frame, label: operation }, worker);
        const line = safeNonNegativeInt(params.line);
        if (line !== undefined)
            return withWorker({ kind: "highlightLines", lineIds: [line], scrollTo: line, label: operation }, worker);
        return undefined;
    }
    case "lines.get": {
        const ids = Array.isArray(params.ids) ? uniqueInts(params.ids) : [];
        if (ids.length > 0)
            return withWorker({ kind: "highlightLines", lineIds: ids, scrollTo: ids[0], label: operation }, worker);
        return undefined;
    }
    case "lines.list":
    case "lines.find": {
        const ids = linesFromResult(result);
        if (ids.length > 0)
            return withWorker({ kind: "highlightLines", lineIds: ids, scrollTo: ids[0], label: operation }, worker);
        const styleName = nonEmptyString(params.style);
        if (styleName)
            return withWorker({ kind: "focusStyle", styleName, label: operation }, worker);
        return undefined;
    }
    case "selection.set": {
        const ids = Array.isArray(params.selected) ? uniqueInts(params.selected) : [];
        const active = safeNonNegativeInt(params.active);
        const lineIds = ids.length > 0 ? ids : active !== undefined ? [active] : [];
        if (lineIds.length > 0) {
            return withWorker({
                kind: "highlightLines",
                lineIds,
                scrollTo: active ?? lineIds[0],
                label: operation,
            }, worker);
        }
        return undefined;
    }
    case "document.apply": {
        if (!Array.isArray(params.edits))
            return undefined;
        const lineIds: number[] = [];
        let styleName: string | undefined;
        for (const edit of params.edits) {
            if (!isObject(edit))
                continue;
            const id = safeNonNegativeInt(edit.line)
                ?? safeNonNegativeInt(edit.after)
                ?? safeNonNegativeInt(edit.before);
            if (id !== undefined)
                lineIds.push(id);
            if (!styleName && (edit.op === "set_style" || edit.op === "delete_style"))
                styleName = nonEmptyString(edit.name);
        }
        const unique = uniqueInts(lineIds);
        const label = nonEmptyString(params.name) ?? operation;
        if (unique.length > 0)
            return withWorker({ kind: "highlightLines", lineIds: unique, scrollTo: unique[0], label }, worker);
        if (styleName)
            return withWorker({ kind: "focusStyle", styleName, label }, worker);
        return undefined;
    }
    case "typeset.check":
    case "typeset.perspective":
    case "typeset.clip":
    case "typeset.drawing":
    case "karaoke.syllables":
    case "karaoke.furigana": {
        const line = safeNonNegativeInt(params.line);
        if (line !== undefined)
            return withWorker({ kind: "highlightLines", lineIds: [line], scrollTo: line, label: operation }, worker);
        return undefined;
    }
    case "typeset.shift":
    case "typeset.hydra":
    case "karaoke.split":
    case "karaoke.snap": {
        const lines = Array.isArray(params.lines) ? uniqueInts(params.lines) : [];
        if (lines.length > 0)
            return withWorker({ kind: "highlightLines", lineIds: lines, scrollTo: lines[0], label: operation }, worker);
        return undefined;
    }
    case "typeset.apply": {
        const lines = Array.isArray(params.lines)
            ? uniqueInts(params.lines.map((entry) => (isObject(entry) ? entry.line : undefined)))
            : [];
        if (lines.length > 0) {
            const label = nonEmptyString(params.name) ?? operation;
            return withWorker({ kind: "highlightLines", lineIds: lines, scrollTo: lines[0], label }, worker);
        }
        return undefined;
    }
    case "audio.peaks":
    case "karaoke.onsets": {
        const startMs = safeTimeMs(params.start);
        const endMs = safeTimeMs(params.end);
        if (startMs !== undefined && endMs !== undefined) {
            return withWorker({
                kind: "focusAudioRange",
                startMs,
                endMs: Math.max(startMs, endMs),
                label: operation,
            }, worker);
        }
        return undefined;
    }
    case "karaoke.time": {
        const ends = Array.isArray(params.ends)
            ? params.ends.map(safeTimeMs).filter((v): v is number => v !== undefined)
            : [];
        if (ends.length >= 2) {
            const startMs = ends[0]!;
            const endMs = Math.max(startMs, ends[ends.length - 1]!);
            return withWorker({ kind: "focusAudioRange", startMs, endMs, label: operation }, worker);
        }
        const line = safeNonNegativeInt(params.line);
        if (line !== undefined)
            return withWorker({ kind: "highlightLines", lineIds: [line], scrollTo: line, label: operation }, worker);
        return undefined;
    }
    case "karaoke.kanji": {
        const lines = uniqueInts([params.romaji, params.kanji]);
        if (lines.length > 0)
            return withWorker({ kind: "highlightLines", lineIds: lines, scrollTo: lines[0], label: operation }, worker);
        return undefined;
    }
    case "karaoke.check": {
        const problems = isObject(result) && Array.isArray(result.problems) ? result.problems : [];
        const lines = uniqueInts(problems.map((entry) => (isObject(entry) ? entry.line : undefined)));
        if (lines.length > 0)
            return withWorker({ kind: "highlightLines", lineIds: lines, scrollTo: lines[0], label: operation }, worker);
        return undefined;
    }
    case "effects.graph":
    case "effects.save":
    case "effects.apply":
    case "effects.preview": {
        const line = safeNonNegativeInt(params.line)
            ?? (isObject(result) ? safeNonNegativeInt(result.line) : undefined);
        const name = nonEmptyString(params.name)
            ?? (isObject(result) ? nonEmptyString(result.name) : undefined);
        const graphId = name ?? (line !== undefined ? String(line) : undefined);
        if (graphId)
            return withWorker({ kind: "focusNodeGraph", graphId, label: operation }, worker);
        return undefined;
    }
    case "effects.edit": {
        const graph = isObject(params.graph) ? params.graph : undefined;
        const graphId = nonEmptyString(graph?.name) ?? nonEmptyString(graph?.id) ?? "graph";
        const nodeId = extractNodeIdFromSteps(params.steps);
        return withWorker({
            kind: "focusNodeGraph",
            graphId,
            ...(nodeId ? { nodeId } : {}),
            label: operation,
        }, worker);
    }
    case "styles.list": {
        const styles = isObject(result) && Array.isArray(result.styles) ? result.styles : [];
        const first = styles.find((s) => isObject(s) && nonEmptyString(s.name));
        const styleName = isObject(first) ? nonEmptyString(first.name) : undefined;
        if (styleName)
            return withWorker({ kind: "focusStyle", styleName, label: operation }, worker);
        return undefined;
    }
    case "fonts.audit": {
        const styleName = firstAuditStyleName(result);
        if (styleName)
            return withWorker({ kind: "focusStyle", styleName, label: operation }, worker);
        return undefined;
    }
    default:
        return undefined;
    }
}

export function focusHintsEqual(a: UiFocusHint, b: UiFocusHint): boolean {
    if (a.kind !== b.kind || a.label !== b.label || a.worker !== b.worker || a.document !== b.document)
        return false;
    switch (a.kind) {
    case "seekVideo":
        return b.kind === "seekVideo" && a.timeMs === b.timeMs && a.frame === b.frame;
    case "highlightLines":
        return b.kind === "highlightLines"
            && a.scrollTo === b.scrollTo
            && a.lineIds.length === b.lineIds.length
            && a.lineIds.every((id, index) => id === b.lineIds[index]);
    case "focusAudioRange":
        return b.kind === "focusAudioRange" && a.startMs === b.startMs && a.endMs === b.endMs;
    case "focusNodeGraph":
        return b.kind === "focusNodeGraph" && a.graphId === b.graphId && a.nodeId === b.nodeId;
    case "focusStyle":
        return b.kind === "focusStyle" && a.styleName === b.styleName;
    }
}

/** Throttles and deduplicates `UiFocusHint` emissions to at most 4 Hz. */
export class FocusHintEmitter {
    private lastSentAt?: number;
    private lastHint?: UiFocusHint;

    constructor(
        private readonly emitFn: (hint: UiFocusHint) => void,
        private readonly now: () => number = () => performance.now(),
        private readonly minIntervalMs: number = kFocusMinIntervalMs,
    ) {}

    emit(hint: UiFocusHint): boolean {
        if (this.lastHint && focusHintsEqual(this.lastHint, hint))
            return false;
        const t = this.now();
        if (this.lastSentAt !== undefined && t - this.lastSentAt < this.minIntervalMs)
            return false;
        this.lastSentAt = t;
        this.lastHint = hint;
        this.emitFn(hint);
        return true;
    }

    reset(): void {
        this.lastSentAt = undefined;
        this.lastHint = undefined;
    }
}
