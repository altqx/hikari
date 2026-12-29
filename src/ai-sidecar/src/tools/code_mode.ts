import type { Edit, Line, Style } from "./api.gen";
import { tool, type Tool } from "./tool_def";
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
export const kMaxSnapshotLines = 200_000;
export const kMaxSnapshotStyles = 10_000;
export const kMaxTimeMs = 9_000_000_000_000;
const kMinInt32 = -2_147_483_648;
const kMaxInt32 = 2_147_483_647;
const kPageSize = 5_000;

export const kDocumentScriptTool: Tool = tool(
    "document_script",
    "Sandboxed JS/TS (doc, tags, time, log) for bulk edits.",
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
                inserted: { type: "array" },
                logs: { type: "array" },
                warnings: { type: "array" },
                returnValue: {},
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
    const safeJsonStringify = JSON.stringify;
    const safeJsonParse = JSON.parse;
    const safeHasOwn = Object.prototype.hasOwnProperty;
    const safeObjectKeys = Object.keys;
    const safeObjectCreate = Object.create;
    const safeObjectFreeze = Object.freeze;
    const safeObjectDefineProperty = Object.defineProperty;
    const safeObjectGetOwnPropertyNames = Object.getOwnPropertyNames;
    const safeObjectGetOwnPropertySymbols = Object.getOwnPropertySymbols;
    const safeObjectGetPrototypeOf = Object.getPrototypeOf;
    const safeArrayIsArray = Array.isArray;
    const safeArrayPush = Array.prototype.push;
    const safeNumberIsSafeInteger = Number.isSafeInteger;
    const safeNumberIsFinite = Number.isFinite;
    const safeNumber = Number;
    const safeMath = Math;
    const safeString = String;
    const safeTypeError = TypeError;
    const safeRangeError = RangeError;
    const safeRegExp = RegExp;
    const safeMap = Map;
    const safeSet = Set;
    const safeFnProto = safeObjectGetPrototypeOf(function () {});
    const safeAsyncFnProto = safeObjectGetPrototypeOf(async function () {});
    const safeGenFnProto = safeObjectGetPrototypeOf(function* () {});
    const safeAsyncGenFnProto = safeObjectGetPrototypeOf(async function* () {});

    const snapshot = safeJsonParse(__hikari_snapshot_json__);
    const limits = safeJsonParse(__hikari_limits_json__);
    delete globalThis.__hikari_snapshot_json__;
    delete globalThis.__hikari_limits_json__;

    const ALLOWED_GLOBALS = new safeSet([
        "globalThis", "undefined", "NaN", "Infinity",
        "isFinite", "isNaN", "parseFloat", "parseInt",
        "decodeURI", "decodeURIComponent", "encodeURI", "encodeURIComponent",
        "Object", "Array", "Boolean", "Number", "BigInt", "String", "Symbol",
        "Math", "Date", "RegExp", "JSON", "Map", "Set", "WeakMap", "WeakSet",
        "Error", "RangeError", "ReferenceError", "SyntaxError", "TypeError", "URIError", "AggregateError",
        "Promise", "Intl",
    ]);

    function scrubKey(key) {
        try { delete globalThis[key]; } catch {}
        if (key in globalThis) {
            try {
                safeObjectDefineProperty(globalThis, key, {
                    value: undefined,
                    writable: false,
                    configurable: false,
                    enumerable: false,
                });
            } catch {}
        }
    }

    for (const key of safeObjectGetOwnPropertyNames(globalThis)) {
        if (!ALLOWED_GLOBALS.has(key)) scrubKey(key);
    }
    for (const sym of safeObjectGetOwnPropertySymbols(globalThis)) {
        scrubKey(sym);
    }
    for (const key of [
        "ShadowRealm", "console", "WebAssembly", "SharedArrayBuffer", "Atomics",
        "eval", "Function", "Proxy", "Reflect", "ArrayBuffer", "DataView",
        "Int8Array", "Uint8Array", "Uint8ClampedArray", "Int16Array", "Uint16Array",
        "Int32Array", "Uint32Array", "Float16Array", "Float32Array", "Float64Array",
        "BigInt64Array", "BigUint64Array", "FinalizationRegistry", "WeakRef",
    ]) {
        scrubKey(key);
    }

    const MAX_TIME_MS = limits.maxTimeMs;
    const MIN_INT32 = -2147483648;
    const MAX_INT32 = 2147483647;

    function utf8ByteLength(str) {
        let bytes = 0;
        for (let i = 0; i < str.length; i++) {
            const code = str.charCodeAt(i);
            if (code < 0x80) {
                bytes += 1;
            } else if (code < 0x800) {
                bytes += 2;
            } else if (code >= 0xd800 && code <= 0xdbff && i + 1 < str.length) {
                const next = str.charCodeAt(i + 1);
                if (next >= 0xdc00 && next <= 0xdfff) {
                    bytes += 4;
                    i++;
                } else {
                    bytes += 3;
                }
            } else {
                bytes += 3;
            }
        }
        return bytes;
    }

    const ALLOWED_LINE_FIELDS = safeObjectFreeze(Object.assign(safeObjectCreate(null), {
        comment: "boolean",
        unconfirmed: "boolean",
        layer: "int32",
        start: "time",
        end: "time",
        style: "string",
        actor: "string",
        marginL: "int32",
        marginR: "int32",
        marginV: "int32",
        effect: "string",
        text: "string",
        translation: "string",
    }));

    const ALLOWED_STYLE_FIELDS = safeObjectFreeze(Object.assign(safeObjectCreate(null), {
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
        borderStyle: "borderStyle",
        outline: "string",
        shadow: "string",
        alignment: "string",
        marginL: "string",
        marginR: "string",
        marginV: "string",
        encoding: "string",
    }));

    const ASS_TAG_NAMES = safeObjectFreeze([
        "distort", "moves3", "moves4", "movevc", "jitter", "alpha", "xbord", "ybord", "xshad", "yshad",
        "iclip", "mover", "1img", "2img", "3img", "4img", "blur", "bord", "shad",
        "fscx", "fscy", "fsvp", "fade", "move", "clip", "rnds", "rndx", "rndy", "rndz", "fsc",
        "1vc", "2vc", "3vc", "4vc", "1va", "2va", "3va", "4va",
        "fsp", "frx", "fry", "frz", "frs", "fax", "fay", "fad", "pos", "org", "pbo", "rnd",
        "1c", "2c", "3c", "4c", "1a", "2a", "3a", "4a", "an", "be", "fn", "fs", "fr", "fe", "kf", "ko", "kt",
        "a", "b", "c", "i", "k", "K", "p", "q", "r", "s", "t", "u", "z",
    ]);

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

    const tags = safeObjectFreeze({
        parse(text) {
            if (typeof text !== "string") throw new safeTypeError("tags.parse expects a string");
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
            if (!safeArrayIsArray(segments)) throw new safeTypeError("tags.format expects an array of segments");
            let out = "";
            for (let i = 0; i < segments.length; i++) {
                const seg = segments[i];
                if (!seg || typeof seg !== "object") throw new safeTypeError("Invalid segment at index " + i);
                if (seg.type === "text") {
                    out += safeString(seg.text ?? "");
                } else if (seg.type === "block") {
                    const items = safeArrayIsArray(seg.items) ? seg.items : [];
                    if (items.length === 0) continue;
                    let inner = "";
                    for (let j = 0; j < items.length; j++) {
                        const item = items[j];
                        if (item.type === "comment") inner += safeString(item.text ?? "");
                        else if (item.type === "tag") inner += "\\" + safeString(item.name ?? "") + safeString(item.value ?? "");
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
            const clean = safeString(tagName).replace(/^\\+/, "");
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
            const clean = safeString(tagName).replace(/^\\+/, "");
            const val = safeString(value);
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
            const clean = safeString(tagName).replace(/^\\+/, "");
            const segments = tags.parse(text);
            for (const seg of segments) {
                if (seg.type === "block") {
                    seg.items = seg.items.filter((item) => !(item.type === "tag" && item.name === clean));
                }
            }
            return tags.format(segments);
        },
    });

    const time = safeObjectFreeze({
        parseMs(raw) {
            if (typeof raw !== "string") throw new safeTypeError("time.parseMs expects an ASS timestamp string");
            const m = /^(\d+):([0-5]\d):([0-5]\d)(?:\.(\d{1,3}))?$/.exec(raw.trim());
            if (!m) throw new safeRangeError("Invalid ASS timestamp: " + raw);
            const h = safeNumber(m[1]);
            const min = safeNumber(m[2]);
            const sec = safeNumber(m[3]);
            const frac = m[4] ? safeNumber(m[4].padEnd(3, "0")) : 0;
            return ((h * 60 + min) * 60 + sec) * 1000 + frac;
        },
        formatMs(ms) {
            if (typeof ms !== "number" || !safeNumberIsFinite(ms)) throw new safeTypeError("time.formatMs expects a finite number");
            const clamped = safeMath.max(0, safeMath.round(ms / 10) * 10);
            const cs = safeMath.floor((clamped % 1000) / 10);
            const totalSec = safeMath.floor(clamped / 1000);
            const sec = totalSec % 60;
            const totalMin = safeMath.floor(totalSec / 60);
            const min = totalMin % 60;
            const hours = safeMath.floor(totalMin / 60);
            return hours + ":" + safeString(min).padStart(2, "0") + ":" + safeString(sec).padStart(2, "0") + "." + safeString(cs).padStart(2, "0");
        },
        snapToKeyframe(ms, keyframes, thresholdMs) {
            if (!safeArrayIsArray(keyframes) || keyframes.length === 0) return ms;
            const threshold = typeof thresholdMs === "number" ? thresholdMs : 150;
            let best = ms;
            let bestDiff = threshold + 1;
            for (let i = 0; i < keyframes.length; i++) {
                const kf = keyframes[i];
                const diff = safeMath.abs(kf - ms);
                if (diff <= threshold && diff < bestDiff) {
                    best = kf;
                    bestDiff = diff;
                }
            }
            return best;
        },
    });

    const lines = snapshot.lines.map((l) => safeObjectFreeze({ ...l }));
    const lineById = new safeMap();
    const originalById = new safeMap();
    const orderById = new safeMap();
    for (const l of lines) {
        orderById.set(l.id, orderById.size);
        lineById.set(l.id, l);
        originalById.set(l.id, l);
    }

    function lineIndex(id) {
        const order = orderById.get(id);
        let low = 0;
        let high = lines.length - 1;
        while (low < high) {
            const mid = (low + high) >>> 1;
            if (orderById.get(lines[mid].id) < order) low = mid + 1;
            else high = mid;
        }
        return low;
    }

    const styles = snapshot.styles.map((s) => safeObjectFreeze({ ...s }));
    const info = snapshot.info.map((entry) => safeObjectFreeze({ ...entry }));
    const selection = safeObjectFreeze({
        active: snapshot.selection.active,
        selected: safeObjectFreeze(snapshot.selection.selected.slice()),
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
            throw new safeRangeError("Mutation payload exceeded " + limits.maxPayloadBytes + " bytes limit.");
        }
    }

    function pushEdit(edit, sampleEntry) {
        if (edits.length >= limits.maxMutations) {
            throw new safeRangeError("Mutation count exceeded limit of " + limits.maxMutations + " edits.");
        }
        accountBytes(utf8ByteLength(safeJsonStringify(edit)));
        safeArrayPush.call(edits, edit);
        summary.totalEdits++;
        if (sampleEntry && sample.length < limits.maxSampleEntries) {
            safeArrayPush.call(sample, sampleEntry);
        }
    }

    function checkFields(fields, spec, kind) {
        if (!fields || typeof fields !== "object" || safeArrayIsArray(fields)) {
            throw new safeTypeError(kind + " fields must be a plain object.");
        }
        const out = safeObjectCreate(null);
        const keys = safeObjectKeys(fields);
        for (let i = 0; i < keys.length; i++) {
            const key = keys[i];
            if (!safeHasOwn.call(spec, key)) throw new safeRangeError("Unknown " + kind + " field: " + key);
            const expected = spec[key];
            const value = fields[key];
            if (expected === "boolean" && typeof value !== "boolean") {
                throw new safeTypeError(kind + " field " + key + " must be a boolean.");
            }
            if (expected === "time") {
                if (typeof value !== "number" || !safeNumberIsSafeInteger(value) || value < 0 || value > MAX_TIME_MS) {
                    throw new safeRangeError(kind + " field " + key + " must be a non-negative safe integer <= " + MAX_TIME_MS + ".");
                }
            }
            if (expected === "int32") {
                if (typeof value !== "number" || !safeNumberIsSafeInteger(value) || value < MIN_INT32 || value > MAX_INT32) {
                    throw new safeRangeError(kind + " field " + key + " must be a 32-bit integer.");
                }
            }
            if (expected === "borderStyle") {
                if (value !== 1 && value !== 3 && value !== 4) {
                    throw new safeRangeError("style field borderStyle must be 1, 3, or 4.");
                }
            }
            if (expected === "string" && typeof value !== "string") {
                throw new safeTypeError(kind + " field " + key + " must be a string.");
            }
            out[key] = value;
        }
        return out;
    }

    function formatArg(arg) {
        if (typeof arg === "string") return arg;
        try { return safeJsonStringify(arg); } catch { return safeString(arg); }
    }

    function log(...args) {
        if (logs.length >= limits.maxLogs) return;
        const text = args.map(formatArg).join(" ");
        const bytes = utf8ByteLength(text);
        if (logBytes + bytes > limits.maxLogBytes) return;
        logBytes += bytes;
        safeArrayPush.call(logs, text);
    }

    const doc = safeObjectFreeze({
        document: snapshot.document,
        revision: snapshot.revision,
        get lines() { return lines.slice(); },
        get styles() { return styles.slice(); },
        get info() { return info.slice(); },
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
                ? new safeRegExp(f.regex, f.ignoreCase ? "i" : "")
                : (f.regex instanceof safeRegExp ? f.regex : null);
            return lines.filter((line) => {
                if (f.style !== undefined && line.style !== f.style) return false;
                if (f.actor !== undefined && line.actor !== f.actor) return false;
                if (f.effect !== undefined && line.effect !== f.effect) return false;
                if (f.comment !== undefined && line.comment !== f.comment) return false;
                if (f.from !== undefined && line.end <= f.from) return false;
                if (f.to !== undefined && line.start >= f.to) return false;
                const fieldVal = safeString(line[f.in || "text"] ?? "");
                if (f.text !== undefined) {
                    const hay = f.ignoreCase ? fieldVal.toLowerCase() : fieldVal;
                    const needle = f.ignoreCase ? safeString(f.text).toLowerCase() : safeString(f.text);
                    if (!hay.includes(needle)) return false;
                }
                if (re && fieldVal.search(re) < 0) return false;
                return true;
            });
        },
        updateLine(id, fields) {
            if (typeof id !== "number" || !safeNumberIsSafeInteger(id) || id < 1) {
                throw new safeTypeError("updateLine id must be a positive integer.");
            }
            const existing = lineById.get(id);
            if (!existing) throw new safeRangeError("No line has id " + id + ".");
            const clean = checkFields(fields, ALLOWED_LINE_FIELDS, "line");
            const before = safeObjectCreate(null);
            const after = safeObjectCreate(null);
            let changed = false;
            const keys = safeObjectKeys(clean);
            for (let i = 0; i < keys.length; i++) {
                const k = keys[i];
                const v = clean[k];
                if (existing[k] !== v) {
                    before[k] = existing[k];
                    after[k] = v;
                    changed = true;
                }
            }
            if (!changed) return false;
            const updated = safeObjectFreeze({ ...existing, ...after });
            lineById.set(id, updated);
            lines[lineIndex(id)] = updated;
            summary.updated++;
            pushEdit({ op: "set_line", line: id, fields: after }, { op: "set_line", line: id, row: existing.row, before, after });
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
            if (position !== undefined && position !== null) {
                if (typeof position !== "object") {
                    throw new safeTypeError("insertLine position must be { after: id } or { before: id }.");
                }
                const side = (position.after ?? null) !== null ? "after" : "before";
                const anchor = position[side] ?? null;
                if (anchor !== null) {
                    if (!lineById.has(anchor)) throw new safeRangeError("No line has id " + safeString(anchor) + ".");
                    edit[side] = anchor;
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
            if (typeof id !== "number" || !safeNumberIsSafeInteger(id) || id < 1) {
                throw new safeTypeError("deleteLine id must be a positive integer.");
            }
            const existing = lineById.get(id);
            if (!existing) throw new safeRangeError("No line has id " + id + ".");
            lineById.delete(id);
            lines.splice(lineIndex(id), 1);
            summary.deleted++;
            const orig = originalById.get(id) ?? existing;
            pushEdit(
                { op: "delete_line", line: id },
                { op: "delete_line", line: id, row: orig.row, before: { start: orig.start, end: orig.end, style: orig.style, text: orig.text } },
            );
            return true;
        },
        moveLine(id, beforeId) {
            if (typeof id !== "number" || !safeNumberIsSafeInteger(id) || id < 1) {
                throw new safeTypeError("moveLine id must be a positive integer.");
            }
            if (!lineById.has(id)) throw new safeRangeError("No line has id " + id + ".");
            const edit = { op: "move_line", line: id, before: null };
            if (beforeId !== undefined && beforeId !== null) {
                if (typeof beforeId !== "number" || !safeNumberIsSafeInteger(beforeId) || beforeId < 1 || !lineById.has(beforeId)) {
                    throw new safeRangeError("No line has id " + beforeId + ".");
                }
                edit.before = beforeId;
            }
            summary.moved++;
            pushEdit(edit, { ...edit, row: lineById.get(id).row });
            return true;
        },
        setStyle(name, fields) {
            if (typeof name !== "string" || name.length === 0) throw new safeTypeError("setStyle name must be a non-empty string.");
            const clean = checkFields(fields ?? {}, ALLOWED_STYLE_FIELDS, "style");
            summary.styles++;
            const edit = { op: "set_style", name, fields: clean };
            pushEdit(edit, edit);
            return true;
        },
        deleteStyle(name) {
            if (typeof name !== "string" || name.length === 0) throw new safeTypeError("deleteStyle name must be a non-empty string.");
            summary.styles++;
            const edit = { op: "delete_style", name };
            pushEdit(edit, edit);
            return true;
        },
        setInfo(key, value) {
            if (typeof key !== "string" || key.length === 0) throw new safeTypeError("setInfo key must be a non-empty string.");
            const edit = { op: "set_info", key, value: value === null || value === undefined ? null : safeString(value) };
            summary.info++;
            pushEdit(edit, edit);
            return true;
        },
        warn(message) {
            if (warnings.length < limits.maxLogs) safeArrayPush.call(warnings, safeString(message));
        },
    });

    function formatError(err) {
        try {
            if (err && typeof err === "object" && typeof err.message === "string" && err.message.length > 0) {
                return typeof err.name === "string" && err.name.length > 0 ? err.name + ": " + err.message : err.message;
            }
            return safeString(err);
        } catch {
            return "Script threw an unprintable error.";
        }
    }

    function fail(err) {
        try {
            return safeJsonStringify({ ok: false, error: formatError(err) });
        } catch {
            return '{"ok":false,"error":"Script failed inside sandbox."}';
        }
    }

    function finalize(returnValue) {
        try {
            let safeReturn = undefined;
            if (returnValue !== undefined) {
                try {
                    const encoded = safeJsonStringify(returnValue);
                    if (encoded !== undefined) {
                        accountBytes(utf8ByteLength(encoded));
                        safeReturn = safeJsonParse(encoded);
                    }
                } catch {
                    safeReturn = safeString(returnValue);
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
            if (utf8ByteLength(out) > limits.maxPayloadBytes) {
                return safeJsonStringify({ ok: false, error: "Script output exceeded " + limits.maxPayloadBytes + " bytes limit." });
            }
            return out;
        } catch (err) {
            return fail(err);
        }
    }

    for (const target of [
        Object, Object.prototype, Array, Array.prototype, String, String.prototype,
        Number, Number.prototype, Boolean, Boolean.prototype, RegExp, RegExp.prototype,
        Map, Map.prototype, Set, Set.prototype, WeakMap, WeakMap.prototype, WeakSet, WeakSet.prototype,
        Date, Date.prototype, Math, JSON, Symbol, Symbol.prototype, BigInt, BigInt.prototype,
        Promise, Promise.prototype, Intl,
        Error, Error.prototype, TypeError, TypeError.prototype, RangeError, RangeError.prototype,
        SyntaxError, SyntaxError.prototype, ReferenceError, ReferenceError.prototype,
        URIError, URIError.prototype, AggregateError, AggregateError.prototype,
        safeFnProto, safeAsyncFnProto, safeGenFnProto, safeAsyncGenFnProto,
    ]) {
        try { safeObjectFreeze(target); } catch {}
    }

    safeObjectDefineProperty(globalThis, "__hikari_invoke__", {
        value: function () {
            const userFn = globalThis.__hikari_user_fn__;
            try { delete globalThis.__hikari_user_fn__; } catch {}
            if (typeof userFn !== "function") {
                return fail(new safeTypeError("Invalid script function."));
            }
            try {
                const value = userFn(doc, tags, time, log);
                return finalize(value);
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
const HostError = Error;
const defineProp = Object.defineProperty;

for (const key of [
    "fetch", "WebSocket", "Worker", "XMLHttpRequest", "importScripts",
    "ShadowRealm", "Bun", "process", "require", "eval", "Function",
    "SharedArrayBuffer", "Atomics", "WebAssembly", "EventSource",
    "ReadableStream", "WritableStream", "TransformStream", "global",
]) {
    try { delete globalThis[key]; } catch {}
    if (key in globalThis) {
        try { defineProp(globalThis, key, { value: undefined, writable: false, configurable: false }); } catch {}
    }
}

self.onmessage = (event) => {
    const { snapshotJson, limitsJson, bootstrapSource, scriptJs, timeoutMs } = event.data;
    try {
        const ctx = vm.createContext(Object.create(null), {
            codeGeneration: { strings: false, wasm: false },
        });
        const VmError = vm.runInContext("Error", ctx, { timeout: Math.min(timeoutMs, 2000) });
        const denyImport = () => {
            throw new VmError("Dynamic import is disabled.");
        };

        ctx.__hikari_snapshot_json__ = snapshotJson;
        ctx.__hikari_limits_json__ = limitsJson;
        vm.runInContext(bootstrapSource, ctx, {
            timeout: Math.min(timeoutMs, 2000),
            importModuleDynamically: denyImport,
        });

        const userFn = vm.compileFunction("\\"use strict\\";\\n" + scriptJs, ["doc", "tags", "time", "log"], {
            parsingContext: ctx,
            importModuleDynamically: denyImport,
        });
        ctx.__hikari_user_fn__ = userFn;

        const serialized = vm.runInContext("__hikari_invoke__()", ctx, {
            timeout: timeoutMs,
            importModuleDynamically: denyImport,
        });
        if (typeof serialized !== "string") {
            send({ ok: false, error: "Sandbox returned invalid payload." });
            return;
        }
        send({ ok: true, json: serialized });
    } catch (error) {
        const message = error instanceof HostError && typeof error.message === "string" && error.message.length > 0
            ? error.message
            : "Script execution failed inside sandbox.";
        send({ ok: false, error: message });
    }
};
`;

const kTranspiler = new Bun.Transpiler({ loader: "ts" });

const kLineFieldTypes: Record<string, "boolean" | "time" | "int32" | "string"> = {
    comment: "boolean",
    unconfirmed: "boolean",
    layer: "int32",
    start: "time",
    end: "time",
    style: "string",
    actor: "string",
    marginL: "int32",
    marginR: "int32",
    marginV: "int32",
    effect: "string",
    text: "string",
    translation: "string",
};

const kStyleFieldTypes: Record<string, "boolean" | "borderStyle" | "string"> = {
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
    borderStyle: "borderStyle",
    outline: "string",
    shadow: "string",
    alignment: "string",
    marginL: "string",
    marginR: "string",
    marginV: "string",
    encoding: "string",
};

function isPlainRecord(value: unknown): value is Record<string, unknown> {
    return typeof value === "object" && value !== null && !Array.isArray(value);
}

function isLineId(value: unknown): value is number {
    return typeof value === "number" && Number.isSafeInteger(value) && value >= 1;
}

function hasOnlyKeys(obj: Record<string, unknown>, allowed: readonly string[]): boolean {
    for (const key of Object.keys(obj)) {
        if (!allowed.includes(key))
            return false;
    }
    return true;
}

function validateLineFields(fields: unknown): string | null {
    if (!isPlainRecord(fields))
        return "line fields must be an object.";
    for (const [key, value] of Object.entries(fields)) {
        if (!Object.prototype.hasOwnProperty.call(kLineFieldTypes, key))
            return `unknown line field: ${key}.`;
        const kind = kLineFieldTypes[key];
        if (kind === "boolean" && typeof value !== "boolean")
            return `line field ${key} must be a boolean.`;
        if (kind === "time" && (typeof value !== "number" || !Number.isSafeInteger(value) || value < 0 || value > kMaxTimeMs))
            return `line field ${key} out of range.`;
        if (kind === "int32" && (typeof value !== "number" || !Number.isSafeInteger(value) || value < kMinInt32 || value > kMaxInt32))
            return `line field ${key} must be a 32-bit integer.`;
        if (kind === "string" && typeof value !== "string")
            return `line field ${key} must be a string.`;
    }
    return null;
}

function validateStyleFields(fields: unknown): string | null {
    if (!isPlainRecord(fields))
        return "style fields must be an object.";
    for (const [key, value] of Object.entries(fields)) {
        if (!Object.prototype.hasOwnProperty.call(kStyleFieldTypes, key))
            return `unknown style field: ${key}.`;
        const kind = kStyleFieldTypes[key];
        if (kind === "boolean" && typeof value !== "boolean")
            return `style field ${key} must be a boolean.`;
        if (kind === "borderStyle" && value !== 1 && value !== 3 && value !== 4)
            return "style field borderStyle must be 1, 3, or 4.";
        if (kind === "string" && typeof value !== "string")
            return `style field ${key} must be a string.`;
    }
    return null;
}

function validateEdit(edit: unknown, index: number): string | null {
    if (!isPlainRecord(edit) || typeof edit.op !== "string")
        return `edit ${index} must be an object with an op.`;
    switch (edit.op) {
    case "set_line": {
        if (!hasOnlyKeys(edit, ["op", "line", "fields"]))
            return `edit ${index}: unexpected keys for set_line.`;
        if (!isLineId(edit.line))
            return `edit ${index}: set_line.line must be a positive integer.`;
        const err = validateLineFields(edit.fields);
        return err ? `edit ${index}: ${err}` : null;
    }
    case "insert_line": {
        if (!hasOnlyKeys(edit, ["op", "after", "before", "fields"]))
            return `edit ${index}: unexpected keys for insert_line.`;
        if (edit.after !== undefined && edit.before !== undefined)
            return `edit ${index}: insert_line cannot specify both after and before.`;
        if (edit.after !== undefined && !isLineId(edit.after))
            return `edit ${index}: insert_line.after must be a positive integer.`;
        if (edit.before !== undefined && !isLineId(edit.before))
            return `edit ${index}: insert_line.before must be a positive integer.`;
        if (edit.fields !== undefined) {
            const err = validateLineFields(edit.fields);
            if (err) return `edit ${index}: ${err}`;
        }
        return null;
    }
    case "delete_line": {
        if (!hasOnlyKeys(edit, ["op", "line"]))
            return `edit ${index}: unexpected keys for delete_line.`;
        return isLineId(edit.line) ? null : `edit ${index}: delete_line.line must be a positive integer.`;
    }
    case "move_line": {
        if (!hasOnlyKeys(edit, ["op", "line", "before"]) || !Object.prototype.hasOwnProperty.call(edit, "before"))
            return `edit ${index}: move_line requires op, line, and before.`;
        if (!isLineId(edit.line))
            return `edit ${index}: move_line.line must be a positive integer.`;
        if (edit.before !== null && !isLineId(edit.before))
            return `edit ${index}: move_line.before must be a positive integer or null.`;
        return null;
    }
    case "set_style": {
        if (!hasOnlyKeys(edit, ["op", "name", "fields"]))
            return `edit ${index}: unexpected keys for set_style.`;
        if (typeof edit.name !== "string" || edit.name.length === 0)
            return `edit ${index}: set_style.name must be a non-empty string.`;
        if (edit.fields !== undefined) {
            const err = validateStyleFields(edit.fields);
            if (err) return `edit ${index}: ${err}`;
        }
        return null;
    }
    case "delete_style": {
        if (!hasOnlyKeys(edit, ["op", "name"]))
            return `edit ${index}: unexpected keys for delete_style.`;
        return typeof edit.name === "string" && edit.name.length > 0
            ? null
            : `edit ${index}: delete_style.name must be a non-empty string.`;
    }
    case "set_info": {
        if (!hasOnlyKeys(edit, ["op", "key", "value"]) || !Object.prototype.hasOwnProperty.call(edit, "value"))
            return `edit ${index}: set_info requires op, key, and value.`;
        if (typeof edit.key !== "string" || edit.key.length === 0)
            return `edit ${index}: set_info.key must be a non-empty string.`;
        if (edit.value !== null && typeof edit.value !== "string")
            return `edit ${index}: set_info.value must be a string or null.`;
        return null;
    }
    default:
        return `edit ${index}: unknown op ${edit.op}.`;
    }
}

export function validateSandboxPayload(raw: unknown, maxMutations: number): SandboxRunResult {
    if (!isPlainRecord(raw))
        return { ok: false, error: "Sandbox output must be an object." };
    if (raw.ok !== true)
        return { ok: false, error: typeof raw.error === "string" && raw.error.length > 0 ? raw.error : "Script failed inside sandbox." };
    if (!Array.isArray(raw.edits) || raw.edits.length > maxMutations)
        return { ok: false, error: `Mutation count exceeded limit of ${maxMutations} edits.` };
    for (let i = 0; i < raw.edits.length; i++) {
        const err = validateEdit(raw.edits[i], i);
        if (err)
            return { ok: false, error: `Sandbox emitted invalid edit (${err})` };
    }
    if (!isPlainRecord(raw.summary))
        return { ok: false, error: "Sandbox output is missing a valid summary." };
    for (const key of ["updated", "inserted", "deleted", "moved", "styles", "info", "totalEdits"]) {
        const val = raw.summary[key];
        if (typeof val !== "number" || !Number.isSafeInteger(val) || val < 0)
            return { ok: false, error: `Sandbox summary.${key} must be a non-negative integer.` };
    }
    if (!Array.isArray(raw.sample) || raw.sample.length > kMaxSampleEntries || !raw.sample.every(isPlainRecord))
        return { ok: false, error: "Sandbox output has invalid sample entries." };
    if (!Array.isArray(raw.logs) || raw.logs.length > kMaxLogs || !raw.logs.every((entry) => typeof entry === "string"))
        return { ok: false, error: "Sandbox output has invalid logs." };
    let totalLogBytes = 0;
    for (const entry of raw.logs) {
        totalLogBytes += Buffer.byteLength(entry, "utf8");
        if (totalLogBytes > kMaxLogBytes)
            return { ok: false, error: "Sandbox logs exceeded byte budget." };
    }
    if (!Array.isArray(raw.warnings) || raw.warnings.length > kMaxLogs || !raw.warnings.every((entry) => typeof entry === "string"))
        return { ok: false, error: "Sandbox output has invalid warnings." };

    return {
        ok: true,
        edits: raw.edits as Edit[],
        summary: raw.summary as unknown as SandboxSummary,
        sample: raw.sample,
        logs: raw.logs,
        warnings: raw.warnings,
        ...(Object.prototype.hasOwnProperty.call(raw, "returnValue") && raw.returnValue !== undefined
            ? { returnValue: raw.returnValue }
            : {}),
    };
}

function isIdentStart(code: number): boolean {
    return (code >= 65 && code <= 90) || (code >= 97 && code <= 122) || code === 95 || code === 36 || code >= 128;
}

function isIdentPart(code: number): boolean {
    return isIdentStart(code) || (code >= 48 && code <= 57);
}

const kRegexPrevKeywords = new Set([
    "return", "case", "throw", "typeof", "void", "delete", "in", "of", "instanceof", "new", "yield", "await", "else",
]);

function skipTrivia(source: string, pos: number): number {
    let i = pos;
    while (i < source.length) {
        const ch = source[i]!;
        if (ch === " " || ch === "\t" || ch === "\r" || ch === "\n" || ch === "\u00a0" || ch === "\ufeff") {
            i++;
            continue;
        }
        if (ch === "/" && source[i + 1] === "/") {
            i += 2;
            while (i < source.length && source[i] !== "\n") i++;
            continue;
        }
        if (ch === "/" && source[i + 1] === "*") {
            i += 2;
            while (i + 1 < source.length && !(source[i] === "*" && source[i + 1] === "/")) i++;
            i = Math.min(i + 2, source.length);
            continue;
        }
        break;
    }
    return i;
}

function assertNoImportSyntax(source: string): void {
    const templateBraceDepths: number[] = [];
    let braceDepth = 0;
    let prevToken = "";
    let prevChar = "";
    let i = 0;

    const scanTemplateTail = () => {
        while (i < source.length) {
            const ch = source[i]!;
            if (ch === "\\") {
                i += 2;
                continue;
            }
            if (ch === "`") {
                i++;
                prevToken = "";
                prevChar = "`";
                return;
            }
            if (ch === "$" && source[i + 1] === "{") {
                i += 2;
                templateBraceDepths.push(braceDepth);
                braceDepth++;
                prevToken = "";
                prevChar = "{";
                return;
            }
            i++;
        }
    };

    while (i < source.length) {
        const nextPos = skipTrivia(source, i);
        if (nextPos !== i) {
            i = nextPos;
            continue;
        }
        const ch = source[i]!;
        if (ch === "'" || ch === "\"") {
            const quote = ch;
            i++;
            while (i < source.length) {
                if (source[i] === "\\") {
                    i += 2;
                    continue;
                }
                if (source[i] === quote) {
                    i++;
                    break;
                }
                i++;
            }
            prevToken = "";
            prevChar = quote;
            continue;
        }
        if (ch === "`") {
            i++;
            scanTemplateTail();
            continue;
        }
        if (ch === "/") {
            const canStartRegex = prevChar === ""
                || "([{,;:=!?&|^+*-%<>~".includes(prevChar)
                || kRegexPrevKeywords.has(prevToken);
            if (canStartRegex) {
                i++;
                let inClass = false;
                while (i < source.length) {
                    const c = source[i]!;
                    if (c === "\\") {
                        i += 2;
                        continue;
                    }
                    if (c === "[") inClass = true;
                    else if (c === "]") inClass = false;
                    else if (c === "/" && !inClass) {
                        i++;
                        while (i < source.length && isIdentStart(source.charCodeAt(i))) i++;
                        break;
                    } else if (c === "\n") {
                        break;
                    }
                    i++;
                }
                prevToken = "";
                prevChar = "/";
                continue;
            }
            i++;
            prevToken = "";
            prevChar = "/";
            continue;
        }
        if (ch === "{") {
            braceDepth++;
            i++;
            prevToken = "";
            prevChar = "{";
            continue;
        }
        if (ch === "}") {
            braceDepth = Math.max(0, braceDepth - 1);
            i++;
            if (templateBraceDepths.length > 0 && templateBraceDepths[templateBraceDepths.length - 1] === braceDepth) {
                templateBraceDepths.pop();
                scanTemplateTail();
                continue;
            }
            prevToken = "";
            prevChar = "}";
            continue;
        }
        if (isIdentStart(source.charCodeAt(i))) {
            const start = i;
            i++;
            while (i < source.length && isIdentPart(source.charCodeAt(i))) i++;
            const word = source.slice(start, i);
            if (word === "import" && prevChar !== ".") {
                const after = skipTrivia(source, i);
                const nextCh = source[after] ?? "";
                if (nextCh === "(" || nextCh === "." || nextCh === "'" || nextCh === "\"" || nextCh === "*" || nextCh === "{"
                    || (after > i && isIdentStart(source.charCodeAt(after)))) {
                    throw new Error("Imports and dynamic import() are forbidden in document_script.");
                }
            }
            prevToken = word;
            prevChar = word[word.length - 1] ?? "";
            continue;
        }
        i++;
        prevToken = "";
        prevChar = ch;
    }
}

export function transpileUserScript(script: string): string {
    assertNoImportSyntax(script);
    const imports = kTranspiler.scanImports(script);
    if (imports.length > 0)
        throw new Error(`Imports and require() are forbidden in document_script (found "${imports[0]!.path}").`);
    const transformed = kTranspiler.transformSync(script).trim();
    assertNoImportSyntax(transformed);
    return transformed;
}

export async function runSandboxedScript(
    snapshot: SandboxSnapshot,
    script: string,
    options: { timeoutMs?: number; maxMutations?: number; maxPayloadBytes?: number; signal?: AbortSignal } = {},
): Promise<SandboxRunResult> {
    if (options.signal?.aborted)
        return { ok: false, error: "document_script was cancelled." };
    if (script.length === 0)
        return { ok: false, error: "document_script: script must not be empty." };
    if (Buffer.byteLength(script, "utf8") > kMaxScriptBytes)
        return { ok: false, error: `document_script: script exceeds ${kMaxScriptBytes} bytes.` };
    if (snapshot.lines.length > kMaxSnapshotLines)
        return { ok: false, error: `document_script: document exceeds ${kMaxSnapshotLines} lines limit.` };
    if (snapshot.styles.length > kMaxSnapshotStyles)
        return { ok: false, error: `document_script: document exceeds ${kMaxSnapshotStyles} styles limit.` };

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
        maxTimeMs: kMaxTimeMs,
    });

    const blobUrl = URL.createObjectURL(new Blob([kWorkerSource], { type: "application/javascript" }));
    return await new Promise<SandboxRunResult>((resolve) => {
        let settled = false;
        let worker: Worker | undefined;
        let timer: ReturnType<typeof setTimeout> | undefined;

        const finish = (result: SandboxRunResult) => {
            if (settled)
                return;
            settled = true;
            if (timer !== undefined)
                clearTimeout(timer);
            options.signal?.removeEventListener("abort", onAbort);
            try {
                worker?.terminate();
            } catch {}
            URL.revokeObjectURL(blobUrl);
            resolve(result);
        };

        const onAbort = () => finish({ ok: false, error: "document_script was cancelled." });
        if (options.signal?.aborted) {
            finish({ ok: false, error: "document_script was cancelled." });
            return;
        }
        options.signal?.addEventListener("abort", onAbort, { once: true });

        timer = setTimeout(() => {
            finish({ ok: false, error: `document_script timed out after ${timeoutMs}ms.` });
        }, timeoutMs + 50);

        try {
            // Bun Worker smol reduces JSC GC headroom; hard heap ceilings are bounded by payload/line caps and 2s wall timeout.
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
                const parsed: unknown = JSON.parse(payload.json);
                finish(validateSandboxPayload(parsed, maxMutations));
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

    const baseRev = firstPage.revision;
    if (stylesRes.revision !== baseRev || infoRes.revision !== baseRev || selRes.revision !== baseRev)
        throw new Error("Document changed while loading snapshot; retry document_script.");

    const totalLines = firstPage.total ?? firstPage.lines.length;
    if (totalLines > kMaxSnapshotLines)
        throw new Error(`Document has ${totalLines} lines, exceeding the ${kMaxSnapshotLines}-line Code Mode limit.`);

    const lines: Line[] = [...firstPage.lines];
    let offset = firstPage.lines.length;
    while (offset < totalLines) {
        const page = await api.call("lines.list", { ...baseParam, offset, limit: kPageSize }, signal);
        if (page.revision !== baseRev)
            throw new Error("Document changed while loading snapshot; retry document_script.");
        if (page.lines.length === 0)
            break;
        lines.push(...page.lines);
        offset += page.lines.length;
    }

    return {
        document: resolvedDoc,
        revision: baseRev,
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
