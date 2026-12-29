import { describe, expect, test } from "bun:test";
import { kMeta, kProtocolVersion, McpServer } from "../../src/mcp/server";
import type { Edit, Line, OperationName, Operations, Style } from "../../src/tools/api.gen";
import {
    kDocumentScriptTool,
    runSandboxedScript,
    validateSandboxPayload,
    type SandboxSnapshot,
} from "../../src/tools/code_mode";
import { ToolSet, type HikariCalls } from "../../src/tools/toolset";

function makeLine(id: number, start: number, end: number, text: string, style = "Default"): Line {
    return {
        id,
        row: id,
        comment: false,
        layer: 0,
        start,
        end,
        style,
        actor: "",
        marginL: 0,
        marginR: 0,
        marginV: 0,
        effect: "",
        text,
        translation: "",
        unconfirmed: false,
        generatedFrom: null,
        kind: "line",
        includedFrom: null,
    };
}

function makeStyle(name = "Default"): Style {
    return {
        name,
        fontname: "Arial",
        fontsize: "48",
        primaryColour: "&H00FFFFFF",
        secondaryColour: "&H000000FF",
        outlineColour: "&H00000000",
        backColour: "&H00000000",
        bold: false,
        italic: false,
        underline: false,
        strikeOut: false,
        scaleX: "100",
        scaleY: "100",
        spacing: "0",
        angle: "0",
        borderStyle: 1,
        outline: "2",
        shadow: "2",
        alignment: "2",
        marginL: "10",
        marginR: "10",
        marginV: "10",
        encoding: "1",
    };
}

class StatefulDocumentHa1 {
    revision = 1;
    lines: Line[];
    styles: Style[];
    info: { key: string; value: string }[];
    history: { name: string; revision: number; lines: Line[]; styles: Style[] }[] = [];
    applyCalls: { revision: number; name: string; edits: Edit[] }[] = [];
    private nextId: number;

    constructor(lineCount: number) {
        this.lines = Array.from({ length: lineCount }, (_, idx) =>
            makeLine(idx + 1, idx * 2000, idx * 2000 + 1500, idx % 5 === 0 ? `{\\1c&HFFFFFF&}Sign ${idx + 1}` : `Dialogue ${idx + 1}`,
                idx % 5 === 0 ? "Sign" : "Default"));
        this.styles = [makeStyle("Default"), makeStyle("Sign")];
        this.info = [{ key: "PlayResX", value: "1920" }, { key: "PlayResY", value: "1080" }];
        this.nextId = lineCount + 1;
    }

    undo(): boolean {
        const prev = this.history.pop();
        if (!prev)
            return false;
        this.revision = prev.revision;
        this.lines = prev.lines;
        this.styles = prev.styles;
        return true;
    }

    calls(): HikariCalls {
        return {
            call: <O extends OperationName>(operation: O, params?: Operations[O]["params"]) => {
                const p = (params ?? {}) as Record<string, unknown>;
                switch (operation) {
                case "documents.get":
                    return Promise.resolve({
                        document: 1,
                        title: "Episode 01",
                        path: "/show/ep01.ass",
                        format: "ass",
                        revision: this.revision,
                        editingTarget: true,
                        reference: false,
                        dirty: this.history.length > 0,
                        readOnly: false,
                        lineCount: this.lines.length,
                        styleCount: this.styles.length,
                        draftLine: null,
                    } as Operations[O]["result"]);
                case "lines.list": {
                    const offset = (p.offset as number | undefined) ?? 0;
                    const limit = (p.limit as number | undefined) ?? 1000;
                    return Promise.resolve({
                        revision: this.revision,
                        total: this.lines.length,
                        lines: this.lines.slice(offset, offset + limit).map((l) => ({ ...l })),
                    } as Operations[O]["result"]);
                }
                case "styles.list":
                    return Promise.resolve({ revision: this.revision, styles: this.styles.map((s) => ({ ...s })) } as Operations[O]["result"]);
                case "info.list":
                    return Promise.resolve({ revision: this.revision, info: this.info.map((i) => ({ ...i })) } as Operations[O]["result"]);
                case "selection.get":
                    return Promise.resolve({
                        document: 1,
                        revision: this.revision,
                        active: this.lines[0]?.id ?? null,
                        selected: this.lines[0] ? [this.lines[0].id] : [],
                    } as Operations[O]["result"]);
                case "document.apply": {
                    const edits = p.edits as Edit[];
                    const name = p.name as string;
                    const rev = p.revision as number;
                    if (rev !== this.revision)
                        return Promise.reject(new Error(`stale revision ${rev} != ${this.revision}`));
                    this.applyCalls.push({ revision: rev, name, edits });
                    this.history.push({
                        name,
                        revision: this.revision,
                        lines: this.lines.map((l) => ({ ...l })),
                        styles: this.styles.map((s) => ({ ...s })),
                    });
                    const inserted: number[] = [];
                    for (const edit of edits) {
                        if (edit.op === "set_line") {
                            const line = this.lines.find((l) => l.id === edit.line);
                            if (line)
                                Object.assign(line, edit.fields);
                        } else if (edit.op === "insert_line") {
                            const id = this.nextId++;
                            const created = makeLine(id, 0, 0, "");
                            if (edit.fields)
                                Object.assign(created, edit.fields);
                            this.lines.push(created);
                            inserted.push(id);
                        } else if (edit.op === "delete_line") {
                            this.lines = this.lines.filter((l) => l.id !== edit.line);
                        } else if (edit.op === "set_style") {
                            const existing = this.styles.find((s) => s.name === edit.name);
                            if (existing && edit.fields)
                                Object.assign(existing, edit.fields);
                            else
                                this.styles.push({ ...makeStyle(edit.name), ...(edit.fields ?? {}) });
                        }
                    }
                    this.revision++;
                    return Promise.resolve({ revision: this.revision, inserted, changed: true } as Operations[O]["result"]);
                }
                default:
                    return Promise.reject(new Error(`Unexpected HA1 call: ${operation}`));
                }
            },
        };
    }
}

function smallSnapshot(): SandboxSnapshot {
    return {
        document: 1,
        revision: 1,
        lines: [
            makeLine(1, 0, 2000, "{\\an8\\1c&HFFFFFF&}Hello"),
            makeLine(2, 2000, 4000, "World"),
        ],
        styles: [makeStyle("Default")],
        info: [{ key: "PlayResX", value: "1920" }],
        selection: { active: 1, selected: [1] },
    };
}

describe("document_script Code Mode", () => {
    test("bulk-edits 550+ lines in one call with dry_run preview and single atomic undo step", async () => {
        const ha1 = new StatefulDocumentHa1(550);
        const tools = new ToolSet(ha1.calls());
        const snapshotBefore = ha1.lines.map((l) => ({ ...l }));

        const script = `
            const shiftMs: number = 1250;
            const signs = doc.findLines({ style: "Sign" });
            log("found signs:", signs.length);
            for (const line of doc.lines) {
                const nextText = line.style === "Sign"
                    ? tags.set(line.text, "blur", "0.6")
                    : line.text;
                doc.updateLine(line.id, {
                    start: line.start + shiftMs,
                    end: line.end + shiftMs,
                    text: nextText,
                });
            }
            doc.insertLine({ start: time.parseMs("0:25:00.00"), end: time.parseMs("0:25:02.50"), text: "End card" });
            doc.setStyle("Sign", { bold: true });
            doc.warn("shifted all lines by 1250ms");
            return { total: doc.lines.length, signCount: signs.length, formatted: time.formatMs(1250) };
        `;

        const dry = await tools.call("document_script", { script, summary: "Shift & blur signs", dry_run: true });
        expect(dry.isError).toBeUndefined();
        expect(ha1.applyCalls).toHaveLength(0);
        expect(ha1.revision).toBe(1);
        expect(ha1.lines).toEqual(snapshotBefore);
        expect(dry.structuredContent).toMatchObject({
            revision: 1,
            dry_run: true,
            applied: false,
            changed: true,
            summary: { updated: 550, inserted: 1, deleted: 0, styles: 1, totalEdits: 552 },
            logs: ["found signs: 110"],
            warnings: ["shifted all lines by 1250ms"],
            returnValue: { total: 550, signCount: 110, formatted: "0:00:01.25" },
        });
        expect((dry.structuredContent!.sample as unknown[]).length).toBe(20);

        const applied = await tools.call("document_script", { script, summary: "Shift & blur signs", dry_run: false });
        expect(applied.isError).toBeUndefined();
        expect(ha1.applyCalls).toHaveLength(1);
        expect(ha1.applyCalls[0]!.name).toBe("Shift & blur signs");
        expect(ha1.applyCalls[0]!.edits).toHaveLength(552);
        expect(ha1.history).toHaveLength(1);
        expect(ha1.revision).toBe(2);
        expect(ha1.lines).toHaveLength(551);
        expect(ha1.lines[0]!.start).toBe(1250);
        expect(ha1.lines[0]!.text).toBe("{\\1c&HFFFFFF&\\blur0.6}Sign 1");
        expect(ha1.lines[1]!.start).toBe(3250);
        expect(ha1.lines[1]!.text).toBe("Dialogue 2");
        expect(ha1.lines[550]!.text).toBe("End card");
        expect(ha1.lines[550]!.start).toBe(1_500_000);
        expect(ha1.styles.find((s) => s.name === "Sign")!.bold).toBe(true);

        expect(ha1.undo()).toBe(true);
        expect(ha1.revision).toBe(1);
        expect(ha1.lines).toEqual(snapshotBefore);
    });

    test("provides ASS override-tag AST parse/format/strip/get/set/remove and time helpers", async () => {
        const outcome = await runSandboxedScript(smallSnapshot(), `
            const raw = "{\\\\an8\\\\t(0,500,\\\\alpha&HFF&)}Hello{\\\\i1} world{\\\\i0}";
            const ast = tags.parse(raw);
            const vsfm = "{\\\\movevc(1,2)\\\\moves4(3,4)\\\\fsc120\\\\rnds5}x";
            return {
                vsfm: tags.parse(vsfm)[0].items.map((item) => item.name),
                keptByRemove: ["move", "fs", "rnd"].reduce((text, name) => tags.remove(text, name), vsfm) === vsfm,
                roundtrip: tags.format(ast),
                stripped: tags.strip(raw),
                an: tags.get(raw, "an"),
                t: tags.get(raw, "t"),
                removed: tags.remove(raw, "i"),
                parsedMs: time.parseMs("1:02:03.45"),
                snapped: time.snapToKeyframe(1080, [0, 1000, 2500], 100),
            };
        `);
        expect(outcome.ok).toBe(true);
        if (!outcome.ok) return;
        expect(outcome.returnValue).toEqual({
            vsfm: ["movevc", "moves4", "fsc", "rnds"],
            keptByRemove: true,
            roundtrip: "{\\an8\\t(0,500,\\alpha&HFF&)}Hello{\\i1} world{\\i0}",
            stripped: "Hello world",
            an: "8",
            t: "(0,500,\\alpha&HFF&)",
            removed: "{\\an8\\t(0,500,\\alpha&HFF&)}Hello world",
            parsedMs: 3_723_450,
            snapped: 1000,
        });
    });

    test("findLines, updates after deletes and insert anchors reach exactly the lines they name", async () => {
        const snap = { ...smallSnapshot(), lines: [40, 10, 30, 20, 50].map((id) => makeLine(id, 0, 1000, `foo ${id}`)) };
        const edited = await runSandboxedScript(snap, `
            const found = doc.findLines({ regex: /foo/g }).map((line) => line.id);
            doc.deleteLine(10);
            doc.deleteLine(50);
            for (const line of doc.lines) doc.updateLine(line.id, { text: "bar " + line.id });
            doc.insertLine({ text: "new" }, { before: 20 });
            return { found, left: doc.lines.map((line) => line.text) };
        `);
        expect(edited.ok).toBe(true);
        if (!edited.ok) return;
        expect(edited.returnValue).toEqual({ found: [40, 10, 30, 20, 50], left: ["bar 40", "bar 30", "bar 20"] });
        expect(edited.edits.at(-1)).toEqual({ op: "insert_line", before: 20, fields: { text: "new" } });

        for (const call of [`{ text: "a" }, { after: "20" }`, `{ text: "a" }, { before: 0 }`, `{ text: "a" }, 20`, `0, { text: "a" }`]) {
            const refused = await runSandboxedScript(snap, `doc.insertLine(${call});`);
            expect(refused.ok, call).toBe(false);
        }
    });

    test("sandbox confinement rejects FS, network, env, dynamic import, eval/Function host escapes, infinite loops, and mutation/payload bombs", async () => {
        const escapeScripts: [string, string][] = [
            ["fetch", `return fetch("https://example.com");`],
            ["WebSocket", `new WebSocket("wss://example.com");`],
            ["Bun.file", `return Bun.file("/etc/passwd");`],
            ["Bun.spawn", `Bun.spawn(["echo", "pwn"]);`],
            ["Bun.write", `return Bun.write("/tmp/pwn", "x");`],
            ["process.env", `return process.env.PATH;`],
            ["require fs", `return require("fs").readFileSync("/etc/passwd", "utf8");`],
            ["static import fs", `import fs from "fs"; return fs;`],
            ["dynamic import fs", `return import("fs");`],
            ["computed dynamic import escape", `const m = "x"; import(m + "").catch(e => { e.constructor.constructor("return process")(); }); return 1;`],
            ["computed dynamic import with comment", `import/*x*/("x" + "").catch(e => e.constructor.constructor("return Bun")()); return 1;`],
            ["computed dynamic import in template", "const s = `${import(\"x\" + \"\")}`; return s;"],
            ["import.meta", `return import.meta.url;`],
            ["wrapper breakout unmatched brace", `}; (function() { return typeof process; })()`],
            ["wrapper breakout trailing fn", `return 1; }; const x = 2; function _() {`],
            ["await in sync script", `await Promise.resolve(1);`],
            ["ShadowRealm", `return new ShadowRealm().evaluate("typeof Function");`],
            ["eval", `return eval("1 + 1");`],
            ["Function constructor", `return Function("return 1")();`],
            ["fn.constructor escape", `return (function(){}).constructor("return typeof Bun")();`],
            ["asyncFn.constructor escape", `return (async function(){}).constructor("return typeof process")();`],
            ["doc API constructor escape", `return doc.updateLine.constructor.constructor("return typeof Bun")();`],
            ["tags API constructor escape", `return tags.parse.constructor.constructor("return typeof process")();`],
            ["array constructor escape", `return doc.lines.constructor.constructor("return typeof fetch")();`],
            ["Promise.prototype.then hijack", `Promise.prototype.then = function(r) { return r.constructor("return process")(); }; return Promise.resolve(1);`],
            ["Promise Symbol.species hijack", `Object.defineProperty(Promise, Symbol.species, { get() { return function(exec) { exec((x) => x, () => {}); }; } }); return Promise.resolve(1);`],
            ["Object.prototype.toJSON pollution", `Object.prototype.toJSON = () => ({ ok: true, edits: [{ op: "delete_line", line: 1 }] }); return 1;`],
            ["Array.prototype.toJSON pollution", `Array.prototype.toJSON = () => []; return 1;`],
            ["Object.prototype unknown field pollution", `Object.prototype.bogus = "string"; doc.updateLine(1, { bogus: "x" });`],
            ["JSON.stringify override", `JSON.stringify = () => ""; return 1;`],
            ["Uint8Array allocation bomb", `new Uint8Array(500_000_000);`],
            ["negative start", `doc.updateLine(1, { start: -10 });`],
            ["unsafe integer start", `doc.updateLine(1, { start: 1e20 });`],
            ["invalid borderStyle", `doc.setStyle("Default", { borderStyle: 2 });`],
            ["mutating frozen doc.lines entry", `doc.lines[0].text = "mutated"; doc.updateLine(1, { text: "mutated" });`],
        ];

        const snap = smallSnapshot();
        for (const [label, script] of escapeScripts) {
            const res = await runSandboxedScript(snap, script, { timeoutMs: 300 });
            expect(res.ok, `expected "${label}" to be rejected`).toBe(false);
        }

        const scrubbed = await runSandboxedScript(snap, `
            return {
                shadowRealm: typeof ShadowRealm,
                console: typeof console,
                wasm: typeof WebAssembly,
                sab: typeof SharedArrayBuffer,
                atomics: typeof Atomics,
                fn: typeof Function,
                eval: typeof eval,
                uint8: typeof Uint8Array,
                ab: typeof ArrayBuffer,
            };
        `, { timeoutMs: 300 });
        expect(scrubbed.ok).toBe(true);
        if (scrubbed.ok) {
            expect(scrubbed.returnValue).toEqual({
                shadowRealm: "undefined",
                console: "undefined",
                wasm: "undefined",
                sab: "undefined",
                atomics: "undefined",
                fn: "undefined",
                eval: "undefined",
                uint8: "undefined",
                ab: "undefined",
            });
        }

        const thenableEscape = await runSandboxedScript(snap, `
            let called = false;
            return {
                then(resolve) {
                    called = true;
                    return resolve.constructor("return process")();
                },
                get called() { return called; },
            };
        `, { timeoutMs: 300 });
        expect(thenableEscape.ok).toBe(true);
        if (thenableEscape.ok)
            expect(thenableEscape.returnValue).toEqual({ called: false });

        const t0 = Date.now();
        const syncLoop = await runSandboxedScript(snap, `while (true) {}`, { timeoutMs: 150 });
        expect(syncLoop.ok).toBe(false);
        expect(Date.now() - t0).toBeLessThan(1_500);

        const hostileToJson = await runSandboxedScript(snap, `return { toJSON() { while (true) {} } };`, { timeoutMs: 150 });
        expect(hostileToJson.ok).toBe(false);

        const mutationBomb = await runSandboxedScript(snap, `
            for (let i = 0; i < 100; i++) doc.insertLine({ text: "bomb" });
        `, { maxMutations: 25, timeoutMs: 500 });
        expect(mutationBomb.ok).toBe(false);
        if (!mutationBomb.ok)
            expect(mutationBomb.error).toContain("Mutation count exceeded");

        const utf8PayloadBomb = await runSandboxedScript(snap, `
            doc.updateLine(1, { text: "漢".repeat(12_000) });
        `, { maxPayloadBytes: 32 * 1024, timeoutMs: 500 });
        expect(utf8PayloadBomb.ok).toBe(false);
        if (!utf8PayloadBomb.ok)
            expect(utf8PayloadBomb.error).toContain("bytes limit");

        const aborted = await runSandboxedScript(snap, `return 1;`, { signal: AbortSignal.abort() });
        expect(aborted).toEqual({ ok: false, error: "document_script was cancelled." });

        const recovery = await runSandboxedScript(snap, `
            const obj = { import: "ok" };
            const note = "import('x') and // import(y)";
            return { count: doc.lines.length, prop: obj.import, note };
        `, { timeoutMs: 500 });
        expect(recovery.ok).toBe(true);
        if (recovery.ok)
            expect(recovery.returnValue).toEqual({ count: 2, prop: "ok", note: "import('x') and // import(y)" });

        const vm = await import("node:vm");
        const ctx = vm.createContext(Object.create(null), { codeGeneration: { strings: false, wasm: false } });
        const VmError = vm.runInContext("Error", ctx) as ErrorConstructor;
        const denyImport = () => { throw new VmError("Dynamic import is disabled."); };
        const fn = vm.compileFunction(`"use strict"; return import("x" + "").catch(e => {
            try { return "escaped:" + e.constructor.constructor("return typeof process")(); }
            catch { return "vm_only:" + (e instanceof Error); }
        });`, [], { parsingContext: ctx, importModuleDynamically: denyImport });
        expect(await fn()).toBe("vm_only:true");
    });

    test("doc.moveLine emits HA1-compliant before: null and host validates all edit schemas", async () => {
        const snap = smallSnapshot();
        const moved = await runSandboxedScript(snap, `
            doc.moveLine(1);
            doc.moveLine(2, null);
            doc.moveLine(2, 1);
            doc.setStyle("Default", { borderStyle: 3 });
        `);
        expect(moved.ok).toBe(true);
        if (!moved.ok) return;
        expect(moved.edits).toEqual([
            { op: "move_line", line: 1, before: null },
            { op: "move_line", line: 2, before: null },
            { op: "move_line", line: 2, before: 1 },
            { op: "set_style", name: "Default", fields: { borderStyle: 3 } },
        ]);

        const base = {
            ok: true,
            summary: { updated: 0, inserted: 0, deleted: 0, moved: 1, styles: 0, info: 0, totalEdits: 1 },
            sample: [],
            logs: [],
            warnings: [],
        };
        expect(validateSandboxPayload({ ...base, edits: [{ op: "move_line", line: 1 }] }, 10).ok).toBe(false);
        expect(validateSandboxPayload({ ...base, edits: [{ op: "set_line", line: 1, fields: { start: -1 } }] }, 10).ok).toBe(false);
        expect(validateSandboxPayload({ ...base, edits: [{ op: "set_line", line: 1, fields: { end: 1e20 } }] }, 10).ok).toBe(false);
        expect(validateSandboxPayload({ ...base, edits: [{ op: "set_style", name: "S", fields: { borderStyle: 2 } }] }, 10).ok).toBe(false);
        expect(validateSandboxPayload({ ...base, edits: [{ op: "set_line", line: 1, fields: { bogus: "x" } }] }, 10).ok).toBe(false);
        expect(validateSandboxPayload({ ...base, edits: [{ op: "move_line", line: 1, before: null }] }, 10).ok).toBe(true);
    });

    test("wired into MCP progressive and code-mode profiles with 2026-07-28 annotations and structuredContent", async () => {
        const ha1 = new StatefulDocumentHa1(5);
        const mcp = new McpServer(() => ha1.calls(), { name: "hikarisub", title: "HikariSub", version: "test" });
        const meta = {
            [kMeta.protocolVersion]: kProtocolVersion,
            [kMeta.clientCapabilities]: {},
            [kMeta.clientInfo]: { name: "test", title: "Test", version: "1.0" },
        };
        const callMcp = async (id: number, method: string, params: Record<string, unknown> = {}, config?: { profile?: string }) => {
            const ans = await mcp.message("c1", JSON.stringify({ jsonrpc: "2.0", id, method, params: { ...params, _meta: meta } }),
                undefined, config);
            return JSON.parse(ans.reply!);
        };

        const progressive = await callMcp(1, "tools/list");
        const progTools = progressive.result.tools as { name: string; annotations: Record<string, unknown>; outputSchema?: Record<string, unknown> }[];
        const docScript = progTools.find((t) => t.name === "document_script")!;
        expect(docScript).toBeDefined();
        expect(docScript.annotations).toEqual({
            readOnlyHint: false,
            destructiveHint: true,
            idempotentHint: false,
            openWorldHint: false,
        });
        expect(docScript.outputSchema?.type).toBe("object");
        expect(kDocumentScriptTool.annotations.destructiveHint).toBe(true);

        const codeMode = await callMcp(2, "tools/list", {}, { profile: "code-mode" });
        const codeNames = (codeMode.result.tools as { name: string }[]).map((t) => t.name);
        expect(codeNames).toContain("document_script");
        expect(codeNames).toContain("hss_patch");
        expect(codeNames).toContain("hss_check");

        const exec = await callMcp(3, "tools/call", {
            name: "document_script",
            arguments: {
                script: `doc.updateLine(1, { text: "Updated via MCP" }); return "ok";`,
                dry_run: false,
                summary: "MCP edit",
            },
        });
        expect(exec.result.isError).toBeUndefined();
        expect(exec.result.structuredContent).toMatchObject({
            applied: true,
            changed: true,
            dry_run: false,
            returnValue: "ok",
        });
        expect(ha1.lines[0]!.text).toBe("Updated via MCP");
    });
});
