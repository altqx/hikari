import type { Edit, Line, Style } from "./api.gen";
import { tool, type Tool } from "./catalogue";
import type { CallToolResult, HikariCalls } from "./toolset";

export const kDefaultTimeoutMs = 2_000;
export const kMaxTimeoutMs = 2_000;
export const kMinTimeoutMs = 50;
export const kMaxPayloadBytes = 64 * 1024 * 1024;
export const kMaxMutations = 50_000;
export const kMaxScriptBytes = 256 * 1024;
export const kMaxLogs = 200;
export const kMaxLogBytes = 64 * 1024;
export const kMaxSampleEntries = 20;
const kPageSize = 5_000;

export const kDocumentScriptTool: Tool = tool(
    "document_script",
    "Sandboxed JS/TS (no I/O, 2s) with doc, tags, time, log for atomic bulk edits.",
    {
        type: "object",
        properties: {
            script: { type: "string" },
            document: { type: "integer" },
            summary: { type: "string" },
            dry_run: { type: "boolean" },
            timeout_ms: { type: "integer" },
        },
        required: ["script"],
        additionalProperties: false,
    },
    "write",
    "core",
    {
        annotations: {
            destructiveHint: true,
            idempotentHint: false,
            openWorldHint: false,
        },
        outputSchema: {
            type: "object",
            properties: {
                revision: { type: "integer" },
                dry_run: { type: "boolean" },
                applied: { type: "boolean" },
                changed: { type: "boolean" },
                summary: { type: "object" },
                sample: { type: "array" },
                logs: { type: "array" },
                warnings: { type: "array" },
            },
            required: ["revision", "dry_run", "applied", "changed", "summary", "sample", "logs", "warnings"],
        },
    },
);

export interface SandboxSnapshot {
    document: number;
    revision: number;
    lines: Line[];
    styles: Style[];
    info: { key: string; value: string }[];
    selection: { active: number | null; selected: number[] };
}

export interface SandboxSummary {
    updated: number;
    inserted: number;
    deleted: number;
    moved: number;
    styles: number;
    info: number;
    totalEdits: number;
}

export interface SandboxRunSuccess {
    ok: true;
    edits: Edit[];
    summary: SandboxSummary;
    sample: Record<string, unknown>[];
    logs: string[];
    warnings: string[];
    returnValue?: unknown;
}

export interface SandboxRunError {
    ok: false;
    error: string;
}

export type SandboxRunResult = SandboxRunSuccess | SandboxRunError;

const kSandboxBootstrapSource = String.raw`
(function () {
    "use strict";
    const snapshot = JSON.parse(__hikari_snapshot_json__);
    const limits = JSON.parse(__hikari_limits_json__);
    delete globalThis.__hikari_snapshot_json__;
    delete globalThis.__hikari_limits_json__;

    for (const key of ["WebAssembly", "SharedArrayBuffer", "Atomics", "eval", "Function"]) {
        try { delete globalThis[key]; } catch {}
    }

    const ALLOWED_LINE_FIELDS = Object.freeze({
        comment: "boolean",
        unconfirmed: "boolean",
        layer: "integer",
        start: "integer",
        end: "integer",
        style: "string",
        actor: "string",
        marginL: "integer",
        marginR: "integer",
        marginV: "integer",
        effect: "string",
        text: "string",
        translation: "string",
    });

    const ALLOWED_STYLE_FIELDS = Object.freeze({
        name: "string",
        fontname: "string",
        fontsize: "string",
        primaryColour: "string",
        secondaryColour: "string",
        outlineColour: "string",
        backColour: "string",
        bold: "boolean",
        italic: "boolean",
        underline: "boolean",
        strikeOut: "boolean",
        scaleX: "string",
        scaleY: "string",
        spacing: "string",
        angle: "string",
        borderStyle: "integer",
        outline: "string",
        shadow: "string",
        alignment: "string",
        marginL: "string",
        marginR: "string",
        marginV: "string",
        encoding: "string",
    });

    const ASS_TAG_NAMES = [
        "distort", "moves3", "jitter", "alpha", "xbord", "ybord", "xshad", "yshad",
        "iclip", "mover", "1img", "2img", "3img", "4img", "blur", "bord", "shad",
        "fscx", "fscy", "fsvp", "fade", "move", "clip", "rndx", "rndy", "rndz",
        "1vc", "2vc", "3vc", "4vc", "1va", "2va", "3va", "4va",
        "fsp", "frx", "fry", "frz", "frs", "fax", "fay", "fad", "pos", "org", "pbo", "rnd",
        "1c", "2c", "3c", "4c", "1a", "2a", "3a", "4a", "an", "be", "fn", "fs", "fr", "fe", "kf", "ko", "kt",
        "a", "b", "c", "i", "k", "K", "p", "q", "r", "s", "t", "u", "z",
    ];

    function matchTagName(content, start, end) {
        const rest = content.slice(start, end);
        for (let i = 0; i < ASS_TAG_NAMES.length; i++) {
            const candidate = ASS_TAG_NAMES[i];
            if (rest.startsWith(candidate)) {
                if (candidate.length === 1 && /[a-zA-Z]/.test(candidate)) {
                    const next = rest[1];
                    if (next && /[a-zA-Z]/.test(next) && candidate !== "r" && candidate !== "t") {
                        continue;
                    }
                }
                return candidate;
            }
        }
        let len = 0;
        while (start + len < end && /[a-zA-Z0-9]/.test(content[start + len])) len++;
        return content.slice(start, start + len);
    }

    function scanTagValueEnd(content, start, end) {
        let depth = 0;
        for (let i = start; i < end; i++) {
            const ch = content[i];
            if (ch === "(") depth++;
            else if (ch === ")" && depth > 0) depth--;
            else if (ch === "\\" && depth === 0) return i;
        }
        return end;
    }

    function parseBlock(content) {
        const items = [];
        const firstSlash = content.indexOf("\\");
        if (firstSlash < 0) {
            if (content.length > 0) items.push({ type: "comment", text: content });
            return items;
        }
        if (firstSlash > 0) items.push({ type: "comment", text: content.slice(0, firstSlash) });
        let pos = firstSlash;
        while (pos < content.length) {
            const nameStart = pos + 1;
            const name = matchTagName(content, nameStart, content.length);
            const valueStart = nameStart + name.length;
            const valueEnd = scanTagValueEnd(content, valueStart, content.length);
            items.push({ type: "tag", name, value: content.slice(valueStart, valueEnd) });
            pos = valueEnd;
        }
        return items;
    }

    const tags = Object.freeze({
        parse(text) {
            if (typeof text !== "string") throw new TypeError("tags.parse expects a string");
            const segments = [];
            let i = 0;
            while (i < text.length) {
                const open = text.indexOf("{", i);
                if (open < 0) {
                    segments.push({ type: "text", text: text.slice(i) });
                    break;
                }
                const close = text.indexOf("}", open + 1);
                if (close < 0) {
                    segments.push({ type: "text", text: text.slice(i) });
                    break;
                }
                if (open > i) segments.push({ type: "text", text: text.slice(i, open) });
                segments.push({ type: "block", items: parseBlock(text.slice(open + 1, close)) });
                i = close + 1;
            }
            return segments;
        },
        format(segments) {
            if (!Array.isArray(segments)) throw new TypeError("tags.format expects an array of segments");
            let out = "";
            for (let i = 0; i < segments.length; i++) {
                const seg = segments[i];
                if (!seg || typeof seg !== "object") throw new TypeError("Invalid segment at index " + i);
                if (seg.type === "text") {
                    out += String(seg.text ?? "");
                } else if (seg.type === "block") {
                    const items = Array.isArray(seg.items) ? seg.items : [];
                    if (items.length === 0) continue;
                    let inner = "";
                    for (let j = 0; j < items.length; j++) {
                        const item = items[j];
                        if (item.type === "comment") inner += String(item.text ?? "");
                        else if (item.type === "tag") inner += "\\" + String(item.name ?? "") + String(item.value ?? "");
                    }
                    out += "{" + inner + "}";
                }
            }
            return out;
        },
        strip(text) {
            return tags.parse(text).filter((s) => s.type === "text").map((s) => s.text).join("");
        },
        get(text, tagName) {
            const clean = String(tagName).replace(/^\\+/, "");
            let found = null;
            for (const seg of tags.parse(text)) {
                if (seg.type !== "block") continue;
                for (const item of seg.items) {
                    if (item.type === "tag" && item.name === clean) found = item.value;
                }
            }
            return found;
        },
        set(text, tagName, value) {
            const clean = String(tagName).replace(/^\\+/, "");
            const val = String(value);
            const segments = tags.parse(text);
            let replaced = false;
            for (const seg of segments) {
                if (seg.type !== "block") continue;
                for (const item of seg.items) {
                    if (item.type === "tag" && item.name === clean) {
                        item.value = val;
                        replaced = true;
                    }
                }
            }
            if (!replaced) {
                if (segments.length > 0 && segments[0].type === "block") {
                    segments[0].items.push({ type: "tag", name: clean, value: val });
                } else {
                    segments.unshift({ type: "block", items: [{ type: "tag", name: clean, value: val }] });
                }
            }
            return tags.format(segments);
        },
        remove(text, tagName) {
            const clean = String(tagName).replace(/^\\+/, "");
            const segments = tags.parse(text);
            for (const seg of segments) {
                if (seg.type === "block") {
                    seg.items = seg.items.filter((item) => !(item.type === "tag" && item.name === clean));
                }
            }
            return tags.format(segments);
        },
    });

    const time = Object.freeze({
        parseMs(raw) {
            if (typeof raw !== "string") throw new TypeError("time.parseMs expects an ASS timestamp string");
            const m = /^(\d+):([0-5]\d):([0-5]\d)(?:\.(\d{1,3}))?$/.exec(raw.trim());
            if (!m) throw new RangeError("Invalid ASS timestamp: " + raw);
            const h = Number(m[1]);
            const min = Number(m[2]);
            const sec = Number(m[3]);
            const frac = m[4] ? Number(m[4].padEnd(3, "0")) : 0;
            return ((h * 60 + min) * 60 + sec) * 1000 + frac;
        },
        formatMs(ms) {
            if (typeof ms !== "number" || !Number.isFinite(ms)) throw new TypeError("time.formatMs expects a finite number");
            const clamped = Math.max(0, Math.round(ms / 10) * 10);
            const cs = Math.floor((clamped % 1000) / 10);
            const totalSec = Math.floor(clamped / 1000);
            const sec = totalSec % 60;
            const totalMin = Math.floor(totalSec / 60);
            const min = totalMin % 60;
            const hours = Math.floor(totalMin / 60);
            return hours + ":" + String(min).padStart(2, "0") + ":" + String(sec).padStart(2, "0") + "." + String(cs).padStart(2, "0");
        },
        snapToKeyframe(ms, keyframes, thresholdMs) {
            if (!Array.isArray(keyframes) || keyframes.length === 0) return ms;
            const threshold = typeof thresholdMs === "number" ? thresholdMs : 150;
            let best = ms;
            let bestDiff = threshold + 1;
            for (let i = 0; i < keyframes.length; i++) {
                const kf = keyframes[i];
                const diff = Math.abs(kf - ms);
                if (diff <= threshold && diff < bestDiff) {
                    best = kf;
                    bestDiff = diff;
                }
            }
            return best;
        },
    });

    const lines = snapshot.lines.map((l) => ({ ...l }));
    const lineById = new Map();
    const originalById = new Map();
    for (const l of lines) {
        lineById.set(l.id, l);
        originalById.set(l.id, { ...l });
    }
    const styles = snapshot.styles.map((s) => ({ ...s }));
    const info = snapshot.info.map((entry) => ({ ...entry }));
    const selection = Object.freeze({
        active: snapshot.selection.active,
        selected: Object.freeze(snapshot.selection.selected.slice()),
    });

    const edits = [];
    const sample = [];
    const logs = [];
    const warnings = [];
    let logBytes = 0;
    let payloadBytes = 0;
    const summary = { updated: 0, inserted: 0, deleted: 0, moved: 0, styles: 0, info: 0, totalEdits: 0 };

    function accountBytes(delta) {
        payloadBytes += delta;
        if (payloadBytes > limits.maxPayloadBytes) {
            throw new RangeError("Mutation payload exceeded " + limits.maxPayloadBytes + " bytes limit.");
        }
    }

    function pushEdit(edit, sampleEntry) {
        if (edits.length >= limits.maxMutations) {
            throw new RangeError("Mutation count exceeded limit of " + limits.maxMutations + " edits.");
        }
        accountBytes(JSON.stringify(edit).length);
        edits.push(edit);
        summary.totalEdits++;
        if (sampleEntry && sample.length < limits.maxSampleEntries) {
            sample.push(sampleEntry);
        }
    }

    function checkFields(fields, spec, kind) {
        if (!fields || typeof fields !== "object" || Array.isArray(fields)) {
            throw new TypeError(kind + " fields must be a plain object.");
        }
        const out = {};
        for (const [key, value] of Object.entries(fields)) {
            const expected = spec[key];
            if (!expected) throw new RangeError("Unknown " + kind + " field: " + key);
            if (expected === "boolean" && typeof value !== "boolean") {
                throw new TypeError(kind + " field " + key + " must be a boolean.");
            }
            if (expected === "integer" && (typeof value !== "number" || !Number.isInteger(value))) {
                throw new TypeError(kind + " field " + key + " must be an integer.");
            }
            if (expected === "string" && typeof value !== "string") {
                throw new TypeError(kind + " field " + key + " must be a string.");
            }
            out[key] = value;
        }
        return out;
    }

    function formatArg(arg) {
        if (typeof arg === "string") return arg;
        try { return JSON.stringify(arg); } catch { return String(arg); }
    }

    function log(...args) {
        if (logs.length >= limits.maxLogs) return;
        const text = args.map(formatArg).join(" ");
        if (logBytes + text.length > limits.maxLogBytes) return;
        logBytes += text.length;
        logs.push(text);
    }

    const doc = Object.freeze({
        document: snapshot.document,
        revision: snapshot.revision,
        get lines() { return lines; },
        get styles() { return styles; },
        get info() { return info; },
        selection,
        getLine(id) {
            return lineById.get(id);
        },
        findLines(filterOrPredicate) {
            if (typeof filterOrPredicate === "function") {
                return lines.filter((line, idx) => Boolean(filterOrPredicate(line, idx)));
            }
            if (!filterOrPredicate || typeof filterOrPredicate !== "object") {
                return lines.slice();
            }
            const f = filterOrPredicate;
            const re = typeof f.regex === "string"
                ? new RegExp(f.regex, f.ignoreCase ? "i" : "")
                : (f.regex instanceof RegExp ? f.regex : null);
            return lines.filter((line) => {
                if (f.style !== undefined && line.style !== f.style) return false;
                if (f.actor !== undefined && line.actor !== f.actor) return false;
                if (f.effect !== undefined && line.effect !== f.effect) return false;
                if (f.comment !== undefined && line.comment !== f.comment) return false;
                if (f.from !== undefined && line.end <= f.from) return false;
                if (f.to !== undefined && line.start >= f.to) return false;
                const fieldVal = String(line[f.in || "text"] ?? "");
                if (f.text !== undefined) {
                    const hay = f.ignoreCase ? fieldVal.toLowerCase() : fieldVal;
                    const needle = f.ignoreCase ? String(f.text).toLowerCase() : String(f.text);
                    if (!hay.includes(needle)) return false;
                }
                if (re && !re.test(fieldVal)) return false;
                return true;
            });
        },
        updateLine(id, fields) {
            if (typeof id !== "number" || !Number.isInteger(id)) throw new TypeError("updateLine id must be an integer.");
            const existing = lineById.get(id);
            if (!existing) throw new RangeError("No line has id " + id + ".");
            const clean = checkFields(fields, ALLOWED_LINE_FIELDS, "line");
            const before = {};
            const after = {};
            let changed = false;
            for (const [k, v] of Object.entries(clean)) {
                if (existing[k] !== v) {
                    before[k] = existing[k];
                    after[k] = v;
                    existing[k] = v;
                    changed = true;
                }
            }
            if (!changed) return false;
            summary.updated++;
            pushEdit({ op: "set_line", line: id, fields: after }, { op: "set_line", line: id, before, after });
            return true;
        },
        insertLine(first, second) {
            let fieldsObj;
            let position;
            if (first === null || first === undefined || typeof first === "number") {
                fieldsObj = second ?? {};
                position = typeof first === "number" ? { after: first } : undefined;
            } else {
                fieldsObj = first;
                position = second;
            }
            const clean = checkFields(fieldsObj, ALLOWED_LINE_FIELDS, "line");
            const edit = { op: "insert_line", fields: clean };
            if (position && typeof position === "object") {
                if (typeof position.after === "number" && Number.isInteger(position.after)) {
                    if (!lineById.has(position.after)) throw new RangeError("No line has id " + position.after + ".");
                    edit.after = position.after;
                } else if (typeof position.before === "number" && Number.isInteger(position.before)) {
                    if (!lineById.has(position.before)) throw new RangeError("No line has id " + position.before + ".");
                    edit.before = position.before;
                }
            }
            summary.inserted++;
            pushEdit(edit, {
                op: "insert_line",
                ...(edit.after !== undefined ? { after: edit.after } : {}),
                ...(edit.before !== undefined ? { before: edit.before } : {}),
                fields: clean,
            });
            return true;
        },
        deleteLine(id) {
            if (typeof id !== "number" || !Number.isInteger(id)) throw new TypeError("deleteLine id must be an integer.");
            const existing = lineById.get(id);
            if (!existing) throw new RangeError("No line has id " + id + ".");
            lineById.delete(id);
            const idx = lines.findIndex((l) => l.id === id);
            if (idx >= 0) lines.splice(idx, 1);
            summary.deleted++;
            const orig = originalById.get(id) ?? existing;
            pushEdit(
                { op: "delete_line", line: id },
                { op: "delete_line", line: id, before: { start: orig.start, end: orig.end, style: orig.style, text: orig.text } },
            );
            return true;
        },
        moveLine(id, beforeId) {
            if (typeof id !== "number" || !Number.isInteger(id)) throw new TypeError("moveLine id must be an integer.");
            if (!lineById.has(id)) throw new RangeError("No line has id " + id + ".");
            const edit = { op: "move_line", line: id };
            if (beforeId !== undefined && beforeId !== null) {
                if (typeof beforeId !== "number" || !Number.isInteger(beforeId) || !lineById.has(beforeId)) {
                    throw new RangeError("No line has id " + beforeId + ".");
                }
                edit.before = beforeId;
            }
            summary.moved++;
            pushEdit(edit, edit);
            return true;
        },
        setStyle(name, fields) {
            if (typeof name !== "string" || name.length === 0) throw new TypeError("setStyle name must be a non-empty string.");
            const clean = checkFields(fields ?? {}, ALLOWED_STYLE_FIELDS, "style");
            summary.styles++;
            const edit = { op: "set_style", name, fields: clean };
            pushEdit(edit, edit);
            return true;
        },
        deleteStyle(name) {
            if (typeof name !== "string" || name.length === 0) throw new TypeError("deleteStyle name must be a non-empty string.");
            summary.styles++;
            const edit = { op: "delete_style", name };
            pushEdit(edit, edit);
            return true;
        },
        setInfo(key, value) {
            if (typeof key !== "string" || key.length === 0) throw new TypeError("setInfo key must be a non-empty string.");
            const edit = { op: "set_info", key, value: value === null || value === undefined ? null : String(value) };
            summary.info++;
            pushEdit(edit, edit);
            return true;
        },
        warn(message) {
            if (warnings.length < limits.maxLogs) warnings.push(String(message));
        },
    });

    const safeJsonStringify = JSON.stringify;
    const safeJsonParse = JSON.parse;
    const safePromiseThen = Promise.prototype.then;

    function formatError(err) {
        try {
            if (err && typeof err === "object" && typeof err.message === "string" && err.message.length > 0) {
                return typeof err.name === "string" && err.name.length > 0 ? err.name + ": " + err.message : err.message;
            }
            return String(err);
        } catch {
            return "Script threw an unprintable error.";
        }
    }

    function finalize(returnValue) {
        try {
            let safeReturn = undefined;
            if (returnValue !== undefined) {
                try {
                    const encoded = safeJsonStringify(returnValue);
                    if (encoded !== undefined) {
                        accountBytes(encoded.length);
                        safeReturn = safeJsonParse(encoded);
                    }
                } catch {
                    safeReturn = String(returnValue);
                }
            }
            const out = safeJsonStringify({
                ok: true,
                edits,
                summary,
                sample,
                logs,
                warnings,
                ...(safeReturn !== undefined ? { returnValue: safeReturn } : {}),
            });
            if (out.length > limits.maxPayloadBytes) {
                return safeJsonStringify({ ok: false, error: "Script output exceeded " + limits.maxPayloadBytes + " bytes limit." });
            }
            return out;
        } catch (err) {
            return safeJsonStringify({ ok: false, error: formatError(err) });
        }
    }

    function fail(err) {
        return safeJsonStringify({ ok: false, error: formatError(err) });
    }

    Object.defineProperty(globalThis, "__hikari_invoke__", {
        value: function (userFn) {
            try {
                const promise = userFn(doc, tags, time, log);
                return safePromiseThen.call(promise, finalize, fail);
            } catch (err) {
                return fail(err);
            }
        },
        writable: false,
        configurable: false,
        enumerable: false,
    });
})();
`;

const kWorkerSource = `
"use strict";
const vm = require("node:vm");
const send = self.postMessage.bind(self);

self.onmessage = async (event) => {
    const { snapshotJson, limitsJson, bootstrapSource, scriptJs, timeoutMs } = event.data;
    try {
        const ctx = vm.createContext(Object.create(null), {
            codeGeneration: { strings: false, wasm: false },
        });
        ctx.__hikari_snapshot_json__ = snapshotJson;
        ctx.__hikari_limits_json__ = limitsJson;
        vm.runInContext(bootstrapSource, ctx, { timeout: Math.min(timeoutMs, 2000) });

        const runner = "__hikari_invoke__((" + scriptJs + "))";
        const resultOrPromise = vm.runInContext(runner, ctx, { timeout: timeoutMs });
        const serialized = typeof resultOrPromise === "string" ? resultOrPromise : await resultOrPromise;
        if (typeof serialized !== "string") {
            send({ ok: false, error: "Sandbox returned invalid payload." });
            return;
        }
        send({ ok: true, json: serialized });
    } catch (error) {
        const message = error instanceof Error ? (error.message || String(error)) : String(error);
        send({ ok: false, error: message });
    }
};
`;

const kTranspiler = new Bun.Transpiler({ loader: "ts" });

export function transpileUserScript(script: string): string {
    const wrapped = `async function __hikari_user_main__(doc, tags, time, log) {\n"use strict";\n${script}\n}`;
    const transformed = kTranspiler.transformSync(wrapped).trim();
    return transformed.endsWith(";") ? transformed.slice(0, -1) : transformed;
}

export async function runSandboxedScript(
    snapshot: SandboxSnapshot,
    script: string,
    options: { timeoutMs?: number; maxMutations?: number; maxPayloadBytes?: number; signal?: AbortSignal } = {},
): Promise<SandboxRunResult> {
    if (script.length === 0)
        return { ok: false, error: "document_script: script must not be empty." };
    if (Buffer.byteLength(script, "utf8") > kMaxScriptBytes)
        return { ok: false, error: `document_script: script exceeds ${kMaxScriptBytes} bytes.` };

    const timeoutMs = Math.min(Math.max(Math.floor(options.timeoutMs ?? kDefaultTimeoutMs), kMinTimeoutMs), kMaxTimeoutMs);
    const maxMutations = options.maxMutations ?? kMaxMutations;
    const maxPayloadBytes = options.maxPayloadBytes ?? kMaxPayloadBytes;

    const snapshotJson = JSON.stringify(snapshot);
    if (Buffer.byteLength(snapshotJson, "utf8") > maxPayloadBytes)
        return { ok: false, error: `document_script: document snapshot exceeds ${maxPayloadBytes} bytes budget.` };

    let scriptJs: string;
    try {
        scriptJs = transpileUserScript(script);
    } catch (error) {
        return { ok: false, error: `Script syntax error: ${error instanceof Error ? error.message : String(error)}` };
    }

    const limitsJson = JSON.stringify({
        maxMutations,
        maxPayloadBytes,
        maxLogs: kMaxLogs,
        maxLogBytes: kMaxLogBytes,
        maxSampleEntries: kMaxSampleEntries,
    });

    const blobUrl = URL.createObjectURL(new Blob([kWorkerSource], { type: "application/javascript" }));
    return await new Promise<SandboxRunResult>((resolve) => {
        let settled = false;
        let worker: Worker | undefined;
        const finish = (result: SandboxRunResult) => {
            if (settled)
                return;
            settled = true;
            clearTimeout(timer);
            options.signal?.removeEventListener("abort", onAbort);
            try {
                worker?.terminate();
            } catch {
                // Worker may already be terminated.
            }
            URL.revokeObjectURL(blobUrl);
            resolve(result);
        };

        const onAbort = () => finish({ ok: false, error: "document_script was cancelled." });
        if (options.signal?.aborted) {
            finish({ ok: false, error: "document_script was cancelled." });
            return;
        }
        options.signal?.addEventListener("abort", onAbort, { once: true });

        const timer = setTimeout(() => {
            finish({ ok: false, error: `document_script timed out after ${timeoutMs}ms.` });
        }, timeoutMs + 50);

        try {
            worker = new Worker(blobUrl, { smol: true });
        } catch (error) {
            finish({ ok: false, error: `Failed to start sandbox worker: ${error instanceof Error ? error.message : String(error)}` });
            return;
        }

        worker.onmessage = (event: MessageEvent<{ ok: boolean; json?: string; error?: string }>) => {
            const payload = event.data;
            if (!payload || typeof payload !== "object") {
                finish({ ok: false, error: "Sandbox worker returned an invalid response." });
                return;
            }
            if (!payload.ok) {
                finish({ ok: false, error: payload.error ?? "Script failed inside sandbox." });
                return;
            }
            if (typeof payload.json !== "string" || Buffer.byteLength(payload.json, "utf8") > maxPayloadBytes) {
                finish({ ok: false, error: `Script output exceeded ${maxPayloadBytes} bytes budget.` });
                return;
            }
            try {
                const parsed = JSON.parse(payload.json) as SandboxRunResult;
                if (!parsed || typeof parsed !== "object" || !parsed.ok) {
                    finish({ ok: false, error: (parsed as SandboxRunError | undefined)?.error ?? "Script failed inside sandbox." });
                    return;
                }
                if (!Array.isArray(parsed.edits) || parsed.edits.length > maxMutations) {
                    finish({ ok: false, error: `Mutation count exceeded limit of ${maxMutations} edits.` });
                    return;
                }
                finish(parsed);
            } catch (error) {
                finish({ ok: false, error: `Failed to decode sandbox output: ${error instanceof Error ? error.message : String(error)}` });
            }
        };

        worker.onerror = (event: ErrorEvent) => {
            finish({ ok: false, error: event.message || "Sandbox worker crashed." });
        };

        worker.postMessage({
            snapshotJson,
            limitsJson,
            bootstrapSource: kSandboxBootstrapSource,
            scriptJs,
            timeoutMs,
        });
    });
}

async function loadSnapshot(api: HikariCalls, docId: number | undefined, signal?: AbortSignal): Promise<SandboxSnapshot> {
    const docParam = docId === undefined ? {} : { document: docId };
    const docInfo = await api.call("documents.get", docParam, signal);
    const resolvedDoc = docInfo.document ?? docId;
    if (resolvedDoc === undefined)
        throw new Error("documents.get returned no document id.");
    const baseParam = { document: resolvedDoc };

    const [stylesRes, infoRes, selRes, firstPage] = await Promise.all([
        api.call("styles.list", baseParam, signal),
        api.call("info.list", baseParam, signal),
        api.call("selection.get", baseParam, signal),
        api.call("lines.list", { ...baseParam, offset: 0, limit: kPageSize }, signal),
    ]);

    const lines: Line[] = [...firstPage.lines];
    const totalLines = firstPage.total ?? lines.length;
    let offset = firstPage.lines.length;
    while (offset < totalLines && lines.length < 200_000) {
        const page = await api.call("lines.list", { ...baseParam, offset, limit: kPageSize }, signal);
        if (page.lines.length === 0)
            break;
        lines.push(...page.lines);
        offset += page.lines.length;
    }

    return {
        document: resolvedDoc,
        revision: firstPage.revision,
        lines,
        styles: stylesRes.styles,
        info: infoRes.info,
        selection: { active: selRes.active, selected: selRes.selected },
    };
}

export async function runDocumentScript(
    api: HikariCalls,
    params: Record<string, unknown>,
    signal?: AbortSignal,
): Promise<CallToolResult> {
    const { script, document: docArg, summary: summaryArg, dry_run = false, timeout_ms } = params;
    if (typeof script !== "string" || script.length === 0)
        return { content: [{ type: "text", text: "document_script: script must be a non-empty string." }], isError: true };
    if (docArg !== undefined && (typeof docArg !== "number" || !Number.isInteger(docArg) || docArg < 1))
        return { content: [{ type: "text", text: "document_script: document must be a positive integer." }], isError: true };
    if (summaryArg !== undefined && (typeof summaryArg !== "string" || summaryArg.length === 0 || summaryArg.length > 200))
        return { content: [{ type: "text", text: "document_script: summary must be a non-empty string (<= 200 chars)." }], isError: true };
    if (typeof dry_run !== "boolean")
        return { content: [{ type: "text", text: "document_script: dry_run must be a boolean." }], isError: true };
    if (timeout_ms !== undefined && (typeof timeout_ms !== "number" || !Number.isInteger(timeout_ms)
        || timeout_ms < kMinTimeoutMs || timeout_ms > kMaxTimeoutMs))
        return { content: [{ type: "text", text: `document_script: timeout_ms must be an integer between ${kMinTimeoutMs} and ${kMaxTimeoutMs}.` }], isError: true };

    const snapshot = await loadSnapshot(api, docArg as number | undefined, signal);
    const outcome = await runSandboxedScript(snapshot, script, {
        timeoutMs: timeout_ms as number | undefined,
        signal,
    });
    if (!outcome.ok)
        return { content: [{ type: "text", text: outcome.error }], isError: true };

    if (dry_run || outcome.edits.length === 0) {
        const structured: Record<string, unknown> = {
            revision: snapshot.revision,
            dry_run,
            applied: !dry_run,
            changed: outcome.edits.length > 0,
            summary: outcome.summary,
            sample: outcome.sample,
            inserted: [],
            logs: outcome.logs,
            warnings: outcome.warnings,
            ...(outcome.returnValue !== undefined ? { returnValue: outcome.returnValue } : {}),
        };
        return { content: [{ type: "text", text: JSON.stringify(structured) }], structuredContent: structured };
    }

    const applied = await api.call("document.apply", {
        document: snapshot.document,
        revision: snapshot.revision,
        name: (summaryArg as string | undefined) ?? "Run document_script",
        edits: outcome.edits,
    }, signal);

    const structured: Record<string, unknown> = {
        revision: applied.revision,
        dry_run: false,
        applied: true,
        changed: applied.changed,
        summary: outcome.summary,
        sample: outcome.sample,
        inserted: applied.inserted,
        logs: outcome.logs,
        warnings: outcome.warnings,
        ...(outcome.returnValue !== undefined ? { returnValue: outcome.returnValue } : {}),
    };
    return { content: [{ type: "text", text: JSON.stringify(structured) }], structuredContent: structured };
}
