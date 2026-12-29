import { describe, expect, test } from "bun:test";
import { Tiktoken } from "js-tiktoken/lite";
import o200k from "js-tiktoken/ranks/o200k_base";
import { inProcessServer } from "../../src/agents/claude";
import { ErrorCode, kProtocolVersion as kSidecarProtocolVersion, Method } from "../../src/protocol";
import { Peer, RpcError } from "../../src/rpc";
import { Sidecar } from "../../src/sidecar";
import { McpError } from "../../src/mcp/errors";
import { kMeta, kProtocolVersion, kRelatedTaskMeta, McpServer, type HttpHeaders, type McpConfig, type McpServerOptions } from "../../src/mcp/server";
import type { TimerHandle } from "../../src/mcp/tasks";
import type { OperationName, Operations } from "../../src/tools/api.gen";
import { tool } from "../../src/tools/catalogue";
import { PluginTools } from "../../src/tools/plugins";
import { audioContent, resourceLinkContent, type CallToolResult, type HikariCalls, type ToolCallContext, type ToolSource } from "../../src/tools/toolset";
import { kMySkill, mySkillAnswers } from "../skills/my_skill";

type Answer = unknown | RpcError | ((params: any, signal?: AbortSignal) => unknown);

interface Call {
    connection: string;
    client?: string;
    operation: string;
    params: unknown;
    signal?: AbortSignal;
}

class FakeHa1 {
    calls: Call[] = [];
    constructor(public answers: Partial<Record<OperationName, Answer>> = {}) {}

    for(connection: string, client: () => string | undefined): HikariCalls {
        return {
            call: <O extends OperationName>(operation: O, params?: Operations[O]["params"], signal?: AbortSignal) => {
                this.calls.push({ connection, client: client(), operation, params, signal });
                const answer = this.answers[operation];
                if (answer instanceof RpcError)
                    return Promise.reject(answer);
                return Promise.resolve((typeof answer === "function" ? answer(params, signal) : answer) as Operations[O]["result"]);
            },
        };
    }
}

class FakeClock {
    time = 1_700_000_000_000;
    private readonly timers: { at: number; fn: () => void; cancelled: boolean }[] = [];

    now = (): number => this.time;

    schedule = (fn: () => void, ms: number): TimerHandle => {
        const entry = { at: this.time + ms, fn, cancelled: false };
        this.timers.push(entry);
        return { cancel: () => { entry.cancelled = true; } };
    };

    advance(ms: number): void {
        this.time += ms;
        for (;;) {
            const due = this.timers.filter((t) => !t.cancelled && t.at <= this.time).sort((a, b) => a.at - b.at)[0];
            if (!due)
                break;
            due.cancelled = true;
            due.fn();
        }
    }
}

const info = { name: "hikarisub", title: "HikariSub", version: "test" };

function server(answers: Partial<Record<OperationName, Answer>> = {},
    extraSources: readonly ToolSource[] = [],
    options: McpServerOptions = {}) {
    const ha1 = new FakeHa1(answers);
    const notified: { connection: string; message: Record<string, unknown> }[] = [];
    const mcp = new McpServer(
        (connection, client) => ha1.for(connection, client),
        info,
        undefined,
        () => extraSources,
        undefined,
        {
            ...options,
            onNotify: (connection, text) => {
                notified.push({ connection, message: JSON.parse(text) });
                options.onNotify?.(connection, text);
            },
        },
    );
    const send = async (message: unknown, connection = "c1", http?: HttpHeaders, config?: McpConfig) => {
        const answer = await mcp.message(connection, typeof message === "string" ? message : JSON.stringify(message), http, config);
        return {
            status: answer.status,
            reply: answer.reply === undefined ? undefined : JSON.parse(answer.reply),
            notifications: (answer.notifications ?? []).map((n) => JSON.parse(n)),
        };
    };
    return { ha1, mcp, send, notified };
}

const meta = (client = "Claude Code", extra: Record<string, unknown> = {}) => ({
    [kMeta.protocolVersion]: kProtocolVersion,
    [kMeta.clientCapabilities]: {},
    [kMeta.clientInfo]: { name: "claude-code", title: client, version: "3.0" },
    ...extra,
});

const request = (id: number, method: string, params: Record<string, unknown> = {}, extraMeta: Record<string, unknown> = {}) =>
    ({ jsonrpc: "2.0", id, method, params: { ...params, _meta: meta("Claude Code", extraMeta) } });

const http = (method: string, name?: string): HttpHeaders => ({ protocolVersion: kProtocolVersion, method, name });

function matchesOutputSchema(value: unknown, schema: Record<string, unknown>): boolean {
    if (schema.type !== "object" || typeof value !== "object" || value === null || Array.isArray(value))
        return false;
    const record = value as Record<string, unknown>;
    for (const key of (schema.required as string[] | undefined) ?? [])
        if (!(key in record))
            return false;
    const props = (schema.properties ?? {}) as Record<string, Record<string, unknown>>;
    for (const [key, propSchema] of Object.entries(props)) {
        if (!(key in record))
            continue;
        const v = record[key];
        const expected = propSchema.type;
        if (expected === "string" && typeof v !== "string") return false;
        if (expected === "boolean" && typeof v !== "boolean") return false;
        if (expected === "integer" && (typeof v !== "number" || !Number.isInteger(v))) return false;
        if (expected === "number" && typeof v !== "number") return false;
        if (expected === "array" && !Array.isArray(v)) return false;
        if (expected === "object" && (typeof v !== "object" || v === null || Array.isArray(v))) return false;
        if (Array.isArray(propSchema.enum) && !propSchema.enum.includes(v)) return false;
    }
    return true;
}

describe("McpServer, 2026-07-28", () => {
    test("server/discover answers the versions, capabilities and server info", async () => {
        const { send } = server();
        const { status, reply } = await send(request(1, "server/discover"));
        expect(status).toBe(200);
        expect(reply.id).toBe(1);
        expect(reply.result).toMatchObject({
            resultType: "complete",
            supportedVersions: [kProtocolVersion],
            capabilities: {
                tools: { listChanged: true },
                resources: {},
                prompts: { listChanged: false },
                tasks: { list: {}, cancel: {}, requests: { tools: { call: {} } } },
                extensions: {
                    "io.modelcontextprotocol/tasks": {},
                    "io.modelcontextprotocol/skills": { directoryRead: true },
                },
                experimental: {
                    "io.modelcontextprotocol/skills": { directoryRead: true },
                },
            },
            _meta: { [kMeta.serverInfo]: info },
        });
        expect(reply.result.instructions).toContain("documents_list");
        expect(reply.result.instructions).toContain("search_tools");
    });

    test("a request without client capabilities, or for another version, is refused with 400", async () => {
        const { send } = server();
        const bare = await send({ jsonrpc: "2.0", id: 1, method: "tools/list",
            params: { _meta: { [kMeta.protocolVersion]: kProtocolVersion } } });
        expect(bare.status).toBe(400);
        expect(bare.reply.error.code).toBe(McpError.invalidParams);

        const future = await send({ jsonrpc: "2.0", id: 2, method: "tools/list",
            params: { _meta: { ...meta(), [kMeta.protocolVersion]: "2027-01-01" } } });
        expect(future.status).toBe(400);
        expect(future.reply.error).toEqual({ code: McpError.unsupportedProtocolVersion,
            message: "Unsupported protocol version", data: { supported: [kProtocolVersion], requested: "2027-01-01" } });
    });

    test("progressive default stays within 4,500 tokens and search_tools activates groups with list_changed", async () => {
        const { ha1, send, notified } = server({ "lines.find": { revision: 3, total: 0, lines: [] } });
        const listed = await send(request(1, "tools/list"));
        const tools = listed.reply.result.tools as Record<string, any>[];
        const names = tools.map((t) => t.name);
        expect(tools.length).toBeGreaterThanOrEqual(20);
        expect(tools.length).toBeLessThanOrEqual(24);
        expect(names).toContain("search_tools");
        expect(names).toContain("lines_find");
        expect(names).toContain("document_apply");
        expect(names).not.toContain("video_frame");
        expect(names).not.toContain("vcs_push");
        expect(listed.reply.result.resultType).toBe("complete");

        const tokens = new Tiktoken(o200k).encode(JSON.stringify(tools)).length;
        expect(tokens).toBeLessThanOrEqual(4_500);

        for (const t of tools) {
            expect(t.annotations).toEqual(expect.objectContaining({
                readOnlyHint: expect.any(Boolean),
                destructiveHint: expect.any(Boolean),
                idempotentHint: expect.any(Boolean),
                openWorldHint: expect.any(Boolean),
            }));
            expect(t.outputSchema?.type).toBe("object");
        }

        const called = await send(request(2, "tools/call", { name: "lines_find", arguments: { text: "Kenobi" } }));
        const expectedPayload = { revision: 3, total: 0, lines: [] };
        expect(called.reply.result).toMatchObject({
            resultType: "complete",
            content: [{ type: "text", text: JSON.stringify(expectedPayload) }],
            structuredContent: expectedPayload,
        });
        const findTool = tools.find((t) => t.name === "lines_find")!;
        expect(matchesOutputSchema(called.reply.result.structuredContent, findTool.outputSchema)).toBe(true);
        expect(ha1.calls.map(({ connection, client, operation, params }) => ({ connection, client, operation, params }))).toEqual([
            { connection: "c1", client: "Claude Code", operation: "skills.list", params: undefined },
            { connection: "c1", client: "Claude Code", operation: "lines.find", params: { text: "Kenobi" } },
        ]);

        const searched = await send(request(3, "tools/call", { name: "search_tools", arguments: { group: "typeset" } }));
        expect(searched.reply.result.structuredContent.tools.length).toBe(12);
        expect(searched.notifications).toEqual([{ jsonrpc: "2.0", method: "notifications/tools/list_changed" }]);
        expect(notified.some((n) => n.connection === "c1" && n.message.method === "notifications/tools/list_changed")).toBe(true);

        const relisted = await send(request(4, "tools/list"));
        const relistedNames = relisted.reply.result.tools.map((t: { name: string }) => t.name);
        expect(relistedNames).toContain("video_frame");
        expect(relistedNames).toContain("typeset_apply");

        const otherSession = await send(request(5, "tools/list"), "c2");
        expect(otherSession.reply.result.tools.map((t: { name: string }) => t.name)).not.toContain("video_frame");

        const unknown = await send(request(6, "tools/call", { name: "format_disk" }));
        expect(unknown.reply.error.code).toBe(McpError.invalidParams);
    });

    test("supports profile=progressive|code-mode|full, groups overrides, bounds and stdio _hikari/mcp.configure", async () => {
        const { send } = server();

        const full = await send(request(1, "tools/list"), "http:s1", http("tools/list"), { profile: "full" });
        expect(full.reply.result.tools.length).toBeGreaterThan(80);
        expect(full.reply.result.tools.map((t: { name: string }) => t.name)).toContain("vcs_push");

        const codeMode = await send(request(2, "tools/list"), "http:s1", http("tools/list"), { profile: "code-mode" });
        const codeNames = codeMode.reply.result.tools.map((t: { name: string }) => t.name);
        expect(codeNames).toContain("search_tools");
        expect(codeNames).toContain("document_apply");
        expect(codeNames).not.toContain("run_command");
        expect(codeNames.length).toBeLessThanOrEqual(12);

        const withGroups = await send(request(3, "tools/list"), "http:s1", http("tools/list"),
            { profile: "code-mode", groups: ["typeset", "typeset", "karaoke"] });
        const groupNames = withGroups.reply.result.tools.map((t: { name: string }) => t.name);
        expect(groupNames).toContain("video_frame");
        expect(groupNames).toContain("karaoke_align");
        expect(groupNames).not.toContain("vcs_push");

        const badProfile = await send(request(4, "tools/list"), "http:s1", http("tools/list"), { profile: "bogus" });
        expect(badProfile.status).toBe(400);
        expect(badProfile.reply.error.code).toBe(McpError.invalidParams);

        const badGroup = await send(request(5, "tools/list"), "http:s1", http("tools/list"), { groups: ["nonexistent"] });
        expect(badGroup.status).toBe(400);
        expect(badGroup.reply.error.code).toBe(McpError.invalidParams);

        const tooManyGroups = await send(request(6, "tools/list"), "http:s1", http("tools/list"),
            { groups: Array.from({ length: 33 }, (_, i) => `g${i}`) });
        expect(tooManyGroups.status).toBe(400);
        expect(tooManyGroups.reply.error.code).toBe(McpError.invalidParams);

        expect((await send({ jsonrpc: "2.0", method: "_hikari/mcp.configure",
            params: { profile: "code-mode", groups: ["translate"] } }, "stdio-1")).status).toBe(202);
        const configured = await send(request(7, "tools/list"), "stdio-1");
        const cfgNames = configured.reply.result.tools.map((t: { name: string }) => t.name);
        expect(cfgNames).toContain("translation_project");
        expect(cfgNames).not.toContain("run_command");

        expect((await send({ jsonrpc: "2.0", method: "_hikari/mcp.configure",
            params: { profile: "invalid-profile", groups: ["translate"] } }, "stdio-2")).status).toBe(202);
        const partial = await send(request(8, "tools/list"), "stdio-2");
        expect(partial.reply.result.tools.map((t: { name: string }) => t.name)).toContain("translation_project");

        expect((await send({ jsonrpc: "2.0", method: "_hikari/mcp.configure",
            params: { profile: "full", groups: ["git"] } }, "http:s2", http("_hikari/mcp.configure"))).status).toBe(202);
        const httpUnchanged = await send(request(9, "tools/list"), "http:s2", http("tools/list"));
        expect(httpUnchanged.reply.result.tools.map((t: { name: string }) => t.name)).not.toContain("vcs_push");
    });

    test("concurrent HTTP sessions isolate activated tools, profile overrides, request IDs and tasks", async () => {
        const pendingByConn = new Map<string, () => void>();
        const { send } = server({
            "documents.list": (_p: unknown, signal?: AbortSignal) => new Promise((resolve, reject) => {
                signal?.addEventListener("abort", () => reject(new RpcError(ErrorCode.requestCancelled, "cancelled")), { once: true });
                const key = pendingByConn.has("a") ? "b" : "a";
                pendingByConn.set(key, () => resolve({ documents: [] }));
            }),
        });

        await send(request(1, "tools/call", { name: "search_tools", arguments: { group: "typeset" } }),
            "http:sess-a", http("tools/call", "search_tools"));

        const sessAList = await send(request(2, "tools/list"), "http:sess-a", http("tools/list"));
        expect(sessAList.reply.result.tools.map((t: { name: string }) => t.name)).toContain("video_frame");

        const sessACodeMode = await send(request(3, "tools/list"), "http:sess-a", http("tools/list"), { profile: "code-mode" });
        expect(sessACodeMode.reply.result.tools.map((t: { name: string }) => t.name)).not.toContain("video_frame");

        const sessBList = await send(request(1, "tools/list"), "http:sess-b", http("tools/list"));
        expect(sessBList.reply.result.tools.map((t: { name: string }) => t.name)).not.toContain("video_frame");

        const taskA = await send(request(4, "tools/call", { name: "documents_list", arguments: {}, task: {} }),
            "http:sess-a", http("tools/call", "documents_list"));
        const taskIdA = taskA.reply.result.task.taskId as string;

        expect((await send(request(2, "tasks/list"), "http:sess-b", http("tasks/list"))).reply.result.tasks).toEqual([]);
        expect((await send(request(3, "tasks/get", { taskId: taskIdA }), "http:sess-b", http("tasks/get"))).reply.error.code)
            .toBe(McpError.invalidParams);
        expect((await send(request(4, "tasks/cancel", { taskId: taskIdA }), "http:sess-b", http("tasks/cancel"))).reply.error.code)
            .toBe(McpError.invalidParams);

        const reqA = send(request(99, "tools/call", { name: "documents_list", arguments: {} }),
            "http:sess-a", http("tools/call", "documents_list"));
        const reqB = send(request(99, "tools/call", { name: "documents_list", arguments: {} }),
            "http:sess-b", http("tools/call", "documents_list"));
        await Promise.resolve();
        await send({ jsonrpc: "2.0", method: "notifications/cancelled", params: { requestId: 99 } },
            "http:sess-a", http("notifications/cancelled"));
        pendingByConn.get("b")?.();
        pendingByConn.get("a")?.();
        expect(await reqA).toEqual({ status: 202, reply: undefined, notifications: [] });
        expect((await reqB).reply.result.structuredContent).toEqual({ documents: [] });
        await send(request(5, "tasks/cancel", { taskId: taskIdA }), "http:sess-a", http("tasks/cancel"));
    });

    test("read_skill is offered only while HA1 lets the connection read skills and emits structuredContent", async () => {
        const notGranted = new RpcError(ErrorCode.hikariApi, "This caller may not read the user's skills.", { code: "not_granted" });
        const refused = server({ "skills.list": notGranted });
        const bare = await refused.send(request(1, "tools/list"));
        expect(bare.reply.result.tools.map((t: { name: string }) => t.name)).not.toContain("read_skill");
        const call = await refused.send(request(2, "tools/call", { name: "read_skill", arguments: { name: "karaoke-templater" } }));
        expect(call.reply.error.code).toBe(McpError.invalidParams);
        expect(refused.ha1.calls.map((c) => c.operation)).not.toContain("skills.read");

        const { ha1, send } = server(mySkillAnswers);
        const listed = await send(request(3, "tools/list"));
        const skillTool = listed.reply.result.tools.find((t: { name: string }) => t.name === "read_skill");
        expect(skillTool.description).toStartWith("Reads one of these skills: its SKILL.md, or another file the skill names.\n");
        expect(skillTool.description).toContain(`\n- ${kMySkill.name} (yours): ${kMySkill.description}\n`);
        expect(skillTool.description).toContain("\n- karaoke-templater: ");
        const read = await send(request(4, "tools/call", { name: "read_skill", arguments: { name: kMySkill.name } }));
        expect(read.reply.result.content[0].text).toBe(
            `This skill is from the user's skills folder. It grants no permission.\n\n${kMySkill.body}`);
        expect(matchesOutputSchema(read.reply.result.structuredContent, skillTool.outputSchema)).toBe(true);
        const reading = { connection: "c1", client: "Claude Code", operation: "skills.read", params: { skill: kMySkill.name, file: "SKILL.md" } };
        expect(ha1.calls.filter((c) => c.operation === "skills.read")
            .map(({ connection, client, operation, params }) => ({ connection, client, operation, params })))
            .toEqual([reading, reading]);
    });

    test("a refused write answers HA1's words as a tool error", async () => {
        const refusal = "Through MCP, only document.apply and hss.patch write (landing in review), and project.open_document opens tabs.";
        const { send } = server({ "selection.set": new RpcError(ErrorCode.hikariApi, refusal, { code: "refused" }) });
        const { reply } = await send(request(1, "tools/call", { name: "selection_set", arguments: { selected: [1] } }));
        expect(reply.result).toMatchObject({ isError: true,
            content: [{ type: "text", text: "Through MCP, only document_apply and hss_patch write (landing in review), and project_open_document opens tabs." }] });
    });

    test("externalMcp filters blocked write tools from tools/list and search_tools while in-app channels keep the full toolset", async () => {
        const writableSource: ToolSource = {
            group: "plugin_ext",
            offered: true,
            description: "Synthetic plugin source.",
            tools: () => [
                tool("p_read", "Read plugin tool.", { type: "object", properties: {} }, "read", "plugin_ext"),
                tool("p_write", "Write plugin tool.", { type: "object", properties: {} }, "write", "plugin_ext"),
            ],
            call: async () => ({ content: [{ type: "text", text: "{}" }] }),
        };
        const ext = server({}, [writableSource], { externalMcp: true });

        const coreList = await ext.send(request(1, "tools/list"));
        const coreNames = coreList.reply.result.tools.map((t: { name: string }) => t.name);
        expect(coreNames).toContain("documents_list");
        expect(coreNames).toContain("document_apply");
        expect(coreNames).toContain("document_script");
        expect(coreNames).toContain("search_tools");
        expect(coreNames).toContain("p_read");
        expect(coreNames).not.toContain("p_write");
        expect(coreNames).not.toContain("files_write");
        expect(coreNames).not.toContain("run_command");

        const fullList = await ext.send(request(2, "tools/list"), "http:e1", http("tools/list"), { profile: "full" });
        const fullNames = fullList.reply.result.tools.map((t: { name: string }) => t.name);
        expect(fullNames).toContain("hss_patch");
        expect(fullNames).toContain("hss_convert");
        expect(fullNames).toContain("project_open_document");
        expect(fullNames).toContain("document_reload");
        expect(fullNames).toContain("document_export");
        expect(fullNames).toContain("document_apply");
        expect(fullNames).toContain("document_script");
        expect(fullNames).not.toContain("files_write");
        expect(fullNames).not.toContain("vcs_push");
        expect(fullNames).not.toContain("p_write");

        const wsSearch = await ext.send(request(3, "tools/call", { name: "search_tools", arguments: { group: "workspace" } }));
        expect(wsSearch.reply.result.structuredContent.tools.map((t: { name: string }) => t.name).sort())
            .toEqual([
                "document_export", "document_reload", "document_resample",
                "project_list_files", "project_open_document", "project_status",
            ]);

        const hssSearch = await ext.send(request(4, "tools/call", { name: "search_tools", arguments: { group: "hss" } }));
        expect(hssSearch.reply.result.structuredContent.tools.map((t: { name: string }) => t.name).sort())
            .toEqual(["hss_check", "hss_convert", "hss_patch"]);

        const blockedCall = await ext.send(request(5, "tools/call", { name: "files_write", arguments: {} }));
        expect(blockedCall.reply.error.code).toBe(McpError.invalidParams);

        const nonDryRunExport = await ext.send(request(6, "tools/call", {
            name: "document_export",
            arguments: { format: "srt", destinationPath: "out.srt" },
        }));
        expect(nonDryRunExport.reply.result.isError).toBe(true);

        const sent: Record<string, unknown>[] = [];
        const peer = new Peer((line) => sent.push(JSON.parse(line)), () => {});
        const feed = (msg: Record<string, unknown>) => peer.feed(Buffer.from(JSON.stringify(msg) + "\n"));
        new Sidecar(peer, { buildId: "test", hikariApiVersion: 1, version: "0.0.0", packages: {} });
        feed({ jsonrpc: "2.0", id: 1, method: Method.initialize,
            params: { protocolVersion: kSidecarProtocolVersion, hikariApiVersion: 1, buildId: "test" } });
        feed({ jsonrpc: "2.0", id: 2, method: Method.sessionNew,
            params: { sessionId: "t1", agent: "codex", model: { providerId: "", model: "" } } });
        feed({ jsonrpc: "2.0", id: 3, method: Method.mcpMessage, params: {
            connection: "local-1",
            text: JSON.stringify(request(10, "tools/list")),
            config: { profile: "full" },
        } });
        feed({ jsonrpc: "2.0", id: 4, method: Method.mcpMessage, params: {
            connection: "channel:t1",
            text: JSON.stringify(request(11, "tools/list")),
            config: { profile: "full" },
        } });
        await new Promise((r) => setTimeout(r, 0));
        for (const call of sent.filter((m) => m.method === Method.apiCall && (m.params as any)?.operation === "skills.list"))
            feed({ jsonrpc: "2.0", id: call.id, result: { skills: [] } });
        await new Promise((r) => setTimeout(r, 0));

        const extTools = JSON.parse((sent.find((m) => m.id === 3 && "result" in m)!.result as { reply: string }).reply)
            .result.tools.map((t: { name: string }) => t.name);
        const chanTools = JSON.parse((sent.find((m) => m.id === 4 && "result" in m)!.result as { reply: string }).reply)
            .result.tools.map((t: { name: string }) => t.name);
        expect(extTools).toContain("hss_patch");
        expect(extTools).toContain("hss_convert");
        expect(extTools).toContain("project_open_document");
        expect(extTools).toContain("document_reload");
        expect(extTools).toContain("document_export");
        expect(extTools).toContain("document_apply");
        expect(extTools).toContain("document_script");
        expect(extTools).not.toContain("files_write");
        expect(extTools).not.toContain("vcs_push");
        expect(chanTools).toContain("files_write");
        expect(chanTools).toContain("vcs_push");
        expect(chanTools).toContain("document_export");
        expect(chanTools).toContain("hss_patch");
        expect(chanTools).toContain("project_open_document");
    });

    test("Streamable HTTP headers must agree with the message", async () => {
        const { send } = server({ "lines.find": { revision: 1, total: 0, lines: [] } });
        const call = request(1, "tools/call", { name: "lines_find", arguments: { text: "a" } });
        expect((await send(call, "http:h1", http("tools/call", "lines_find"))).status).toBe(200);
        const encoded = `=?base64?${Buffer.from("lines_find").toString("base64")}?=`;
        expect((await send(call, "http:h1", http("tools/call", encoded))).status).toBe(200);

        for (const headers of [{ ...http("tools/call", "lines_find"), protocolVersion: "2025-11-25" },
                               http("tools/list", "lines_find"), http("tools/call", "lines_get"), http("tools/call")]) {
            const { status, reply } = await send(call, "http:h1", headers);
            expect(status).toBe(400);
            expect(reply.error.code).toBe(McpError.headerMismatch);
        }
        const legacyBody = await send({ jsonrpc: "2.0", id: 2, method: "tools/list" }, "http:h1", http("tools/list"));
        expect(legacyBody.status).toBe(400);
    });
});

describe("McpServer prompts, audio and resource_link", () => {
    test("prompts/list and prompts/get list, validate and render prompt templates", async () => {
        const { send } = server();
        const listed = await send(request(1, "prompts/list"));
        const names = listed.reply.result.prompts.map((p: { name: string }) => p.name);
        expect(names).toEqual(["inspect-document", "typeset-sign", "qc-scene", "translate-lines", "episode-swarm"]);

        const got = await send(
            request(2, "prompts/get", { name: "translate-lines", arguments: { language: "English", document: "2" } }),
            "http:p1",
            http("prompts/get", "translate-lines"),
        );
        expect(got.status).toBe(200);
        expect(got.reply.result.messages[0]).toMatchObject({ role: "user", content: { type: "text" } });
        expect(got.reply.result.messages[0].content.text).toContain("English");
        expect(got.reply.result.messages[0].content.text).toContain("Document 2");

        const missingArg = await send(request(3, "prompts/get", { name: "translate-lines", arguments: {} }));
        expect(missingArg.reply.error.code).toBe(McpError.invalidParams);

        const badArgType = await send(request(4, "prompts/get", { name: "inspect-document", arguments: { document: 2 } }));
        expect(badArgType.reply.error.code).toBe(McpError.invalidParams);

        const unknown = await send(request(5, "prompts/get", { name: "nope" }));
        expect(unknown.reply.error.code).toBe(McpError.invalidParams);
    });

    test("tools/call preserves audio and resource_link content blocks with structuredContent", async () => {
        const mediaSource: ToolSource = {
            group: "media_test",
            offered: true,
            description: "Synthetic media clip source.",
            tools: () => [tool("clip_preview", "Returns an audio clip and resource link.",
                { type: "object", properties: {} }, "read", "media_test", {
                    outputSchema: { type: "object", properties: { clipId: { type: "string" } }, required: ["clipId"] },
                })],
            call: async (): Promise<CallToolResult> => ({
                content: [
                    { type: "text", text: "Preview ready." },
                    audioContent(Buffer.from("RIFF").toString("base64"), "audio/wav"),
                    resourceLinkContent({
                        uri: "hikari://clips/clip-1",
                        name: "clip-1.mp4",
                        mimeType: "video/mp4",
                        description: "Burned QA clip",
                    }),
                ],
                structuredContent: { clipId: "clip-1" },
            }),
        };
        const { send } = server({}, [mediaSource]);
        const res = await send(request(1, "tools/call", { name: "clip_preview", arguments: {} }));
        expect(res.reply.result.content).toEqual([
            { type: "text", text: "Preview ready." },
            { type: "audio", data: Buffer.from("RIFF").toString("base64"), mimeType: "audio/wav" },
            {
                type: "resource_link",
                uri: "hikari://clips/clip-1",
                name: "clip-1.mp4",
                mimeType: "video/mp4",
                description: "Burned QA clip",
            },
        ]);
        expect(res.reply.result.structuredContent).toEqual({ clipId: "clip-1" });
    });
});

describe("McpServer io.modelcontextprotocol/tasks", () => {
    function makeAsyncSource() {
        const active: {
            resolve: (res: CallToolResult) => void;
            reject: (err: Error) => void;
            ctx: ToolCallContext;
            aborted: boolean;
        }[] = [];
        const source: ToolSource = {
            group: "jobs",
            offered: true,
            description: "Async test jobs.",
            tools: () => [tool("long_job", "Runs asynchronously.", { type: "object", properties: { mode: { type: "string" } } },
                "read", "jobs", { outputSchema: { type: "object", properties: { done: { type: "boolean" } }, required: ["done"] } })],
            call: (_name, args, ctx) => new Promise((resolve, reject) => {
                const slot = { resolve, reject, ctx: ctx!, aborted: false };
                ctx?.signal.addEventListener("abort", () => {
                    slot.aborted = true;
                }, { once: true });
                active.push(slot);
                if (args.mode === "throw")
                    reject(new Error("boom"));
            }),
        };
        return { source, active };
    }

    test("supports create, poll, progress notifications, list and tasks/result", async () => {
        const { source, active } = makeAsyncSource();
        const { send, notified } = server({}, [source]);

        const created = await send(request(1, "tools/call",
            { name: "long_job", arguments: {}, task: { ttl: 60_000 } },
            { progressToken: "prog-1" }));
        expect(created.status).toBe(200);
        const taskId = created.reply.result.task.taskId as string;
        expect(created.reply.result.task).toMatchObject({ taskId, status: "working", ttl: 60_000 });

        await Promise.resolve();
        expect(active.length).toBe(1);

        const polled = await send(request(2, "tasks/get", { taskId }));
        expect(polled.reply.result).toMatchObject({ taskId, status: "working" });

        const listed = await send(request(3, "tasks/list"));
        expect(listed.reply.result.tasks.map((t: { taskId: string }) => t.taskId)).toEqual([taskId]);

        active[0]!.ctx.reportProgress(50, 100, "Encoding 50%");
        expect(notified.some((n) => n.message.method === "notifications/tasks/status"
            && (n.message.params as any).statusMessage === "Encoding 50%")).toBe(true);
        expect(notified.some((n) => n.message.method === "notifications/progress"
            && (n.message.params as any).progressToken === "prog-1"
            && (n.message.params as any).progress === 50
            && (n.message.params as any)._meta?.[kRelatedTaskMeta]?.taskId === taskId)).toBe(true);

        const resultPromise = send(request(4, "tasks/result", { taskId }));
        active[0]!.resolve({
            content: [
                { type: "text", text: JSON.stringify({ done: true }) },
                resourceLinkContent({ uri: "hikari://clips/out", name: "out.mp4", mimeType: "video/mp4" }),
            ],
            structuredContent: { done: true },
        });
        const finalRes = await resultPromise;
        expect(finalRes.reply.result).toMatchObject({
            resultType: "complete",
            structuredContent: { done: true },
            _meta: {
                [kRelatedTaskMeta]: { taskId },
                [kMeta.serverInfo]: info,
            },
        });
        expect(finalRes.reply.result.content[1]).toEqual({
            type: "resource_link", uri: "hikari://clips/out", name: "out.mp4", mimeType: "video/mp4",
        });

        const afterGet = await send(request(5, "tasks/get", { taskId }));
        expect(afterGet.reply.result.status).toBe("completed");
    });

    test("supports cancel, error, deterministic timeout, bounded history, ttl validation order and disconnect cleanup", async () => {
        const clock = new FakeClock();
        const { source, active } = makeAsyncSource();
        const { mcp, send } = server({}, [source], {
            tasks: { maxHistory: 2, defaultTimeoutMs: 500, now: clock.now, schedule: clock.schedule },
        });

        const c1 = await send(request(1, "tools/call", { name: "long_job", arguments: {}, task: {} }));
        const id1 = c1.reply.result.task.taskId as string;
        await Promise.resolve();
        const cancelled = await send(request(2, "tasks/cancel", { taskId: id1 }));
        expect(cancelled.reply.result.status).toBe("cancelled");
        expect(active[0]!.aborted).toBe(true);
        expect((await send(request(3, "tasks/cancel", { taskId: id1 }))).reply.error.code).toBe(McpError.invalidParams);
        expect((await send(request(4, "tasks/result", { taskId: id1 }))).reply.error.code).toBe(McpError.invalidRequest);

        const c2 = await send(request(5, "tools/call", { name: "long_job", arguments: { mode: "throw" }, task: {} }));
        const id2 = c2.reply.result.task.taskId as string;
        const errRes = await send(request(6, "tasks/result", { taskId: id2 }));
        expect(errRes.reply.result.isError).toBe(true);
        expect(errRes.reply.result.content[0].text).toContain("boom");
        expect((await send(request(7, "tasks/get", { taskId: id2 }))).reply.result.status).toBe("failed");

        const badTtl = await send(request(8, "tools/call", { name: "long_job", arguments: {}, task: { ttl: -1 } }));
        expect(badTtl.reply.error.code).toBe(McpError.invalidParams);
        expect((await send(request(9, "tasks/get", { taskId: id1 }))).reply.result.status).toBe("cancelled");

        const c3 = await send(request(10, "tools/call", { name: "long_job", arguments: {}, task: {} }));
        const id3 = c3.reply.result.task.taskId as string;
        expect((await send(request(11, "tasks/get", { taskId: id1 }))).reply.error.code).toBe(McpError.invalidParams);

        const waitingTimeout = send(request(12, "tasks/result", { taskId: id3 }));
        clock.advance(500);
        const timedOut = await waitingTimeout;
        expect(timedOut.reply.result.isError).toBe(true);
        expect(timedOut.reply.result.content[0].text).toContain("timed out");
        expect((await send(request(13, "tasks/get", { taskId: id3 }))).reply.result.status).toBe("failed");

        const { source: s2, active: active2 } = makeAsyncSource();
        const srv2 = server({}, [s2], { tasks: { defaultTimeoutMs: 60_000, now: clock.now, schedule: clock.schedule } });
        const started = await srv2.send(request(1, "tools/call", { name: "long_job", arguments: {}, task: {} }), "drop-me");
        const dropId = started.reply.result.task.taskId as string;
        await Promise.resolve();
        const waiting = srv2.send(request(2, "tasks/result", { taskId: dropId }), "drop-me");
        srv2.mcp.closed("drop-me");
        expect(active2[0]!.aborted).toBe(true);
        const afterDrop = await waiting;
        expect(afterDrop.reply.error.code).toBe(McpError.internalError);
        mcp.closed("c1");
    });

    test("tasks/cancel propagates AbortSignal into in-flight HA1 and plugin tool calls", async () => {
        let ha1Aborted = false;
        let pluginAborted = false;
        const plugins = new PluginTools((_method, _params, signal) => new Promise((_resolve, reject) => {
            signal?.addEventListener("abort", () => {
                pluginAborted = true;
                reject(new RpcError(ErrorCode.requestCancelled, "cancelled"));
            }, { once: true });
        }));
        plugins.set([{
            name: "p_slow_read",
            description: "Slow plugin read",
            readOnly: true,
            inputSchema: { type: "object", properties: {} },
        }]);
        const { send } = server({
            "lines.list": (_params: unknown, signal?: AbortSignal) => new Promise((_resolve, reject) => {
                signal?.addEventListener("abort", () => {
                    ha1Aborted = true;
                    reject(new RpcError(ErrorCode.requestCancelled, "cancelled"));
                }, { once: true });
            }),
        }, [plugins.readOnlySource()]);

        const ha1Task = await send(request(1, "tools/call", { name: "lines_list", arguments: {}, task: {} }));
        const pluginTask = await send(request(2, "tools/call", { name: "p_slow_read", arguments: {}, task: {} }));
        await Promise.resolve();
        await send(request(3, "tasks/cancel", { taskId: ha1Task.reply.result.task.taskId }));
        await send(request(4, "tasks/cancel", { taskId: pluginTask.reply.result.task.taskId }));
        expect(ha1Aborted).toBe(true);
        expect(pluginAborted).toBe(true);

        const sent: Record<string, unknown>[] = [];
        const peer = new Peer((line) => sent.push(JSON.parse(line)), () => {});
        const feed = (msg: Record<string, unknown>) => peer.feed(Buffer.from(JSON.stringify(msg) + "\n"));
        new Sidecar(peer, { buildId: "test", hikariApiVersion: 1, version: "0.0.0", packages: {} });
        feed({ jsonrpc: "2.0", id: 1, method: Method.initialize, params: { protocolVersion: kSidecarProtocolVersion, hikariApiVersion: 1, buildId: "test" } });
        feed({ jsonrpc: "2.0", id: 2, method: Method.mcpMessage, params: {
            connection: "local-1",
            text: JSON.stringify(request(10, "tools/call", { name: "documents_list", arguments: {}, task: {} })),
        } });
        await new Promise((r) => setTimeout(r, 0));
        const createReply = sent.find((m) => m.id === 2 && "result" in m)!.result as { reply: string };
        const taskId = JSON.parse(createReply.reply).result.task.taskId as string;
        const apiCall = sent.find((m) => m.method === Method.apiCall)!;
        expect(apiCall.id).toBeDefined();

        feed({ jsonrpc: "2.0", id: 3, method: Method.mcpMessage, params: {
            connection: "local-1",
            text: JSON.stringify(request(11, "tasks/cancel", { taskId })),
        } });
        await new Promise((r) => setTimeout(r, 0));
        expect(sent.some((m) => m.method === Method.cancelRequest && (m.params as any)?.requestId === apiCall.id)).toBe(true);
    });

    test("timing group discovery activates align_run and executes it over MCP tasks with progress and cancellation", async () => {
        let alignAborted = false;
        let resolveFirst!: (v: unknown) => void;
        let calls = 0;
        const { send, notified } = server({
            "align.run": (_params: unknown, signal?: AbortSignal) => {
                calls++;
                if (calls === 1) {
                    return new Promise((resolve) => {
                        resolveFirst = resolve;
                    });
                }
                return new Promise((_resolve, reject) => {
                    signal?.addEventListener("abort", () => {
                        alignAborted = true;
                        reject(new RpcError(ErrorCode.requestCancelled, "cancelled"));
                    }, { once: true });
                });
            },
        });

        const searched = await send(request(1, "tools/call", { name: "search_tools", arguments: { group: "timing" } }));
        expect(searched.reply.result.structuredContent.tools.map((t: { name: string }) => t.name).sort()).toEqual([
            "align_run", "audio_silence_segments", "timing_apply_lead", "timing_fix_overlaps", "timing_snap_to_keyframes",
        ]);
        expect(searched.notifications).toEqual([{ jsonrpc: "2.0", method: "notifications/tools/list_changed" }]);

        const created = await send(request(2, "tools/call", {
            name: "align_run",
            arguments: { program: "auto", dryRun: true },
            task: { ttl: 60_000 },
        }, { progressToken: "align-1" }));
        const taskId = created.reply.result.task.taskId as string;
        await Promise.resolve();
        expect(notified.some((n) => n.message.method === "notifications/progress"
            && (n.message.params as any).progressToken === "align-1"
            && (n.message.params as any).progress === 0)).toBe(true);

        const resultPromise = send(request(3, "tasks/result", { taskId }));
        const payload = {
            document: 1,
            revision: 2,
            program: "whisperx",
            dryRun: true,
            changed: true,
            scannedCount: 1,
            affectedCount: 1,
            truncated: false,
            words: [{ text: "hello", startMs: 1000, endMs: 1400 }],
            changes: [{ line: 1, beforeStartMs: 900, beforeEndMs: 1500, afterStartMs: 1000, afterEndMs: 1400, matchedWords: 1 }],
        };
        resolveFirst(payload);
        const completed = await resultPromise;
        expect(completed.reply.result.structuredContent).toEqual(payload);
        expect(notified.some((n) => n.message.method === "notifications/progress"
            && (n.message.params as any).progressToken === "align-1"
            && (n.message.params as any).progress === 1)).toBe(true);

        const cancelTask = await send(request(4, "tools/call", {
            name: "align_run",
            arguments: { program: "auto" },
            task: {},
        }));
        const cancelId = cancelTask.reply.result.task.taskId as string;
        await Promise.resolve();
        const cancelled = await send(request(5, "tasks/cancel", { taskId: cancelId }));
        expect(cancelled.reply.result.status).toBe("cancelled");
        expect(alignAborted).toBe(true);
    });

    test("overlapping requests keep notifications isolated and inProcessServer receives async task notifications", async () => {
        const { source, active } = makeAsyncSource();
        const { mcp, send } = server({}, [source]);

        const created = await send(request(1, "tools/call", { name: "long_job", arguments: {}, task: {} }, { progressToken: "p-overlap" }));
        const taskId = created.reply.result.task.taskId as string;
        await Promise.resolve();

        const waitingResult = send(request(2, "tasks/result", { taskId }));
        const searchRes = await send(request(3, "tools/call", { name: "search_tools", arguments: { group: "typeset" } }));
        expect(searchRes.notifications).toEqual([{ jsonrpc: "2.0", method: "notifications/tools/list_changed" }]);

        active[0]!.ctx.reportProgress(80, 100, "Almost done");
        active[0]!.resolve({ content: [{ type: "text", text: JSON.stringify({ done: true }) }], structuredContent: { done: true } });
        const finished = await waitingResult;
        expect(finished.notifications).toEqual([]);
        expect(finished.reply.result.structuredContent).toEqual({ done: true });

        const delivered: Record<string, unknown>[] = [];
        let onMessage: ((m: unknown) => void) | undefined;
        const sdkServer = inProcessServer(mcp, "claude:t1");
        await sdkServer.instance.connect({
            set onmessage(fn: ((m: unknown) => void) | undefined) { onMessage = fn; },
            get onmessage() { return onMessage; },
            send: async (m: unknown) => { delivered.push(m as Record<string, unknown>); },
            start: async () => {},
        });
        onMessage!(request(10, "tools/call", { name: "long_job", arguments: {}, task: {} }, { progressToken: "p-sdk" }));
        await new Promise((r) => setTimeout(r, 0));
        const sdkTaskId = (delivered.find((m) => m.id === 10)!.result as any).task.taskId as string;
        active[1]!.ctx.reportProgress(40, 100, "Halfway");
        active[1]!.resolve({ content: [{ type: "text", text: JSON.stringify({ done: true }) }], structuredContent: { done: true } });
        await new Promise((r) => setTimeout(r, 0));

        expect(delivered.some((m) => m.method === "notifications/progress"
            && (m.params as any).progressToken === "p-sdk"
            && (m.params as any).progress === 40)).toBe(true);
        expect(delivered.some((m) => m.method === "notifications/tasks/status"
            && (m.params as any).taskId === sdkTaskId
            && (m.params as any).status === "completed")).toBe(true);
        await sdkServer.instance.close();
    });
});

describe("McpServer, before 2026-07-28", () => {
    test("initialize agrees on the client's version when HikariSub speaks it, else the newest", async () => {
        const { send } = server();
        const known = await send({ jsonrpc: "2.0", id: 1, method: "initialize", params: { protocolVersion: "2025-06-18",
            capabilities: {}, clientInfo: { name: "codex", version: "1" } } });
        expect(known.reply.result).toEqual({
            protocolVersion: "2025-06-18",
            capabilities: {
                tools: { listChanged: true },
                resources: {},
                prompts: { listChanged: false },
                tasks: { list: {}, cancel: {}, requests: { tools: { call: {} } } },
                extensions: {
                    "io.modelcontextprotocol/tasks": {},
                    "io.modelcontextprotocol/skills": { directoryRead: true },
                },
                experimental: {
                    "io.modelcontextprotocol/skills": { directoryRead: true },
                },
            },
            serverInfo: info,
            instructions: expect.any(String),
        });
        const unknown = await send({ jsonrpc: "2.0", id: 2, method: "initialize",
            params: { protocolVersion: "2023-01-01", capabilities: {}, clientInfo: { name: "x", version: "1" } } }, "c2");
        expect(unknown.reply.result.protocolVersion).toBe("2025-11-25");
        expect(unknown.reply.result.resultType).toBeUndefined();
    });

    test("the client named in initialize runs the connection's calls", async () => {
        const { ha1, mcp, send } = server({ "documents.list": { documents: [] } });
        await send({ jsonrpc: "2.0", id: 1, method: "initialize", params: { protocolVersion: "2025-11-25",
            capabilities: {}, clientInfo: { name: "codex", version: "1" } } });
        expect((await send({ jsonrpc: "2.0", method: "notifications/initialized" })).status).toBe(202);
        await send({ jsonrpc: "2.0", id: 2, method: "tools/call", params: { name: "documents_list" } });
        mcp.closed("c1");
        await send({ jsonrpc: "2.0", id: 3, method: "tools/call", params: { name: "documents_list" } });
        expect(ha1.calls.map((c) => c.client)).toEqual(["codex", undefined]);
    });

    test("server/discover needs _meta", async () => {
        const { send } = server();
        const { status, reply } = await send({ jsonrpc: "2.0", id: 1, method: "server/discover" });
        expect(status).toBe(400);
        expect(reply.error.code).toBe(McpError.invalidParams);
    });
});

describe("McpServer messages", () => {
    test("malformed messages, batches and unknown methods get JSON-RPC errors with their HTTP status", async () => {
        const { send } = server();
        expect(await send("{")).toEqual({ status: 400, reply: { jsonrpc: "2.0", id: null,
            error: { code: McpError.parse, message: "Parse error" } }, notifications: [] });
        expect((await send([request(1, "ping")])).reply.error.code).toBe(McpError.invalidRequest);
        expect((await send({ id: 1, method: "ping" })).status).toBe(400);
        expect((await send({ jsonrpc: "2.0", id: true, method: "ping" })).reply.error.code).toBe(McpError.invalidRequest);
        const unknown = await send(request(1, "bogus/method"));
        expect(unknown.status).toBe(404);
        expect(unknown.reply.error.code).toBe(McpError.methodNotFound);
        expect(await send({ jsonrpc: "2.0", id: 9, result: {} })).toEqual({ status: 202, reply: undefined, notifications: [] });
        expect((await send(request(2, "tools/list", { cursor: "x" }))).reply.error.code).toBe(McpError.invalidParams);
        expect((await send(request(3, "ping"))).reply.result.resultType).toBe("complete");
    });

    test("a cancelled request gets no reply", async () => {
        let release!: (value: unknown) => void;
        const { send } = server({ "documents.list": () => new Promise((resolve) => { release = resolve; }) });
        const pending = send({ jsonrpc: "2.0", id: 5, method: "tools/call", params: { name: "documents_list" } });
        await new Promise((resolve) => setTimeout(resolve, 0));
        expect((await send({ jsonrpc: "2.0", method: "notifications/cancelled", params: { requestId: 5 } })).status)
            .toBe(202);
        release({ documents: [] });
        expect(await pending).toEqual({ status: 202, reply: undefined, notifications: [] });
    });
});

describe("McpServer resources", () => {
    const documents = { documents: [{ document: 1, title: "ep01.ass", revision: 7 }, { document: 4, title: "ep02.ass" }] };

    test("lists each open Document's state, workspace resources, hikari://spec/* docs and templates", async () => {
        const { send } = server({ "documents.list": documents });
        const { reply } = await send(request(1, "resources/list"));
        const uris = reply.result.resources.map((r: { uri: string }) => r.uri);
        expect(uris).toEqual([
            "hikari://documents",
            "hikari://documents/1",
            "hikari://documents/1/lines",
            "hikari://documents/1/styles",
            "hikari://documents/1/info",
            "hikari://documents/1/hss",
            "hikari://documents/1/blocks",
            "hikari://documents/1/diagnostics",
            "hikari://documents/1/selection",
            "hikari://documents/4",
            "hikari://documents/4/lines",
            "hikari://documents/4/styles",
            "hikari://documents/4/info",
            "hikari://documents/4/hss",
            "hikari://documents/4/blocks",
            "hikari://documents/4/diagnostics",
            "hikari://documents/4/selection",
            "hikari://document/hss",
            "hikari://nodes/catalogue",
            "hikari://media/active",
            "hikari://fonts/active",
            "hikari://app/commands",
            "hikari://app/panels",
            "hikari://spec/hss",
            "hikari://spec/node-editor",
            "hikari://spec/motion-and-perspective",
            "hikari://spec/karaoke-templates",
            "hikari://spec/fonts-and-styles",
            "hikari://spec/mux-and-burn",
        ]);
        expect(reply.result.resources[2]).toMatchObject({ name: "document-1-lines", title: "ep01.ass: Lines",
            mimeType: "application/json" });
        const templates = await send(request(2, "resources/templates/list"));
        const templateUris = templates.reply.result.resourceTemplates.map((t: { uriTemplate: string }) => t.uriTemplate);
        expect(templateUris).toContain("hikari://documents/{document}/lines");
        expect(templateUris).toContain("hikari://documents/{document}/hss");
        expect(templateUris).toContain("hikari://spec/{topic}");
        expect(templateUris).toContain("hikari://clips/{clipId}");
        expect(templateUris).toContain("skill://{name}/{path}");
    });

    test("reads live hikari:// workspace resources, hikari://spec/* docs and hikari://clips/{id}", async () => {
        const { send } = server({
            "hss.inspect": {
                document: 1,
                revision: 5,
                isHss: true,
                source: "HikariSub Source 1\nfont-file: fonts/Gandhi.otf 0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef\n\n[style Default]\nfont: 72 Gandhi Sans\n",
                blocks: [{ id: null, kind: "style", name: "Default", start: null, end: null, line: null, includedFrom: null }],
                diagnostics: [{ severity: "warning", kind: "source", message: "Example warning", line: 4, column: 1 }],
            },
            "nodes.catalogue": {
                nodes: [
                    {
                        id: "textures.image",
                        category: "textures",
                        summary: "An image file beside the script.",
                        inputs: [{ name: "offset", type: "Point" }],
                        outputs: [{ name: "texture", type: "Texture" }],
                        params: {
                            type: "object",
                            properties: {
                                file: { type: "string", default: "" },
                                scale: { type: "number", default: 100 },
                                channel: { enum: ["luma", "alpha", "red", "green", "blue"], default: "luma" },
                            },
                        },
                        since: 1,
                    },
                ],
            },
            "media.active": {
                video: {
                    open: true,
                    path: "ep04.mkv",
                    width: 1920,
                    height: 1080,
                    aspect: [16, 9],
                    fps: 23.976,
                    frameCount: 34560,
                    duration: 1441440,
                    frameShown: 120,
                    keyframes: [0, 240],
                    renderer: "vsfiltermod",
                    streams: [{ index: 0, kind: "video" }, { index: 1, kind: "audio" }],
                },
                audio: { open: true, ready: true, duration: 1441440, sampleRate: 48000, channels: 2 },
            },
            "documents.get": { document: 1, title: "ep04.hss", format: "hss", revision: 5 },
            "styles.list": { revision: 5, styles: [{ name: "Default", fontname: "Gandhi Sans" }] },
            "lines.list": { revision: 5, total: 2, lines: [
                { id: 1, row: 1, comment: false, text: "{\\fnNoto Serif JP}Sign" },
                { id: 2, row: 2, comment: false, text: "{\\p1\\fnIgnoredDrawingFont}m 0 0 l 10 10" },
            ] },
            "commands.list": { commands: [{ command: "GLOBAL_SAVE", name: "Save", window: "global", enabled: true, keys: ["Ctrl+S"], kind: "hotkey" }] },
            "panels.list": { panels: [{ id: "grid", title: "Subtitles", open: true, floating: false, focused: true }] },
            "problems.list": { document: 1, revision: 5, problems: [] },
            "blocks.list": { revision: 5, total: 1, blocks: [{ id: null, kind: "style", name: "Default" }] },
            "selection.get": { document: 1, revision: 5, active: 1, selected: [1] },
        }, [], {
            clips: (id) => id === "qa-clip-1"
                ? { uri: `hikari://clips/${id}`, mimeType: "video/mp4", blob: Buffer.from("mp4").toString("base64") }
                : undefined,
        });

        const activeHss = await send(request(1, "resources/read", { uri: "hikari://document/hss" }));
        expect(JSON.parse(activeHss.reply.result.contents[0].text)).toMatchObject({
            isHss: true,
            diagnostics: [{ severity: "warning", kind: "source" }],
        });

        const docHss = await send(request(2, "resources/read", { uri: "hikari://documents/1/hss" }));
        expect(JSON.parse(docHss.reply.result.contents[0].text).isHss).toBe(true);

        const nodes = await send(request(3, "resources/read", { uri: "hikari://nodes/catalogue" }));
        const parsedNodes = JSON.parse(nodes.reply.result.contents[0].text);
        expect(parsedNodes.count).toBe(1);
        expect(parsedNodes.nodes[0]).toMatchObject({
            id: "textures.image",
            example: { id: "textures_image", type: "textures.image", fields: { file: "", scale: 100, channel: "luma" } },
        });

        const media = await send(request(4, "resources/read", { uri: "hikari://media/active" }));
        expect(JSON.parse(media.reply.result.contents[0].text)).toMatchObject({
            video: { path: "ep04.mkv", width: 1920, height: 1080, fps: 23.976, renderer: "vsfiltermod" },
            audio: { sampleRate: 48000, channels: 2 },
        });

        const fonts = await send(request(5, "resources/read", { uri: "hikari://fonts/active" }));
        expect(JSON.parse(fonts.reply.result.contents[0].text)).toMatchObject({
            fonts: [
                { family: "Gandhi Sans", styles: ["Default"], inlineLineCount: 0 },
                { family: "Noto Serif JP", styles: [], inlineLineCount: 1 },
            ],
            attachedFiles: [{ path: "fonts/Gandhi.otf" }],
        });

        const cmds = await send(request(6, "resources/read", { uri: "hikari://app/commands" }));
        expect(JSON.parse(cmds.reply.result.contents[0].text).commands[0].command).toBe("GLOBAL_SAVE");

        const panels = await send(request(7, "resources/read", { uri: "hikari://app/panels" }));
        expect(JSON.parse(panels.reply.result.contents[0].text).panels[0].id).toBe("grid");

        const diag = await send(request(8, "resources/read", { uri: "hikari://documents/1/diagnostics" }));
        expect(JSON.parse(diag.reply.result.contents[0].text).hssDiagnostics).toHaveLength(1);

        const sel = await send(request(9, "resources/read", { uri: "hikari://documents/1/selection" }));
        expect(JSON.parse(sel.reply.result.contents[0].text).selected).toEqual([1]);

        const blocks = await send(request(10, "resources/read", { uri: "hikari://documents/1/blocks" }));
        expect(JSON.parse(blocks.reply.result.contents[0].text).total).toBe(1);

        const specChecks: [string, string][] = [
            ["hikari://spec/hss", "HikariSub Source 1"],
            ["hikari://spec/node-editor", "textures.image"],
            ["hikari://spec/motion-and-perspective", "typeset_perspective"],
            ["hikari://spec/karaoke-templates", "inline_fx"],
            ["hikari://spec/fonts-and-styles", "ADR 0007"],
            ["hikari://spec/mux-and-burn", "VSFilterMod"],
        ];
        for (const [uri, needle] of specChecks) {
            const res = await send(request(11, "resources/read", { uri }));
            expect(res.status).toBe(200);
            expect(res.reply.result.contents[0].mimeType).toBe("text/markdown");
            expect(res.reply.result.contents[0].text).toContain(needle);
        }

        const clipOk = await send(request(12, "resources/read", { uri: "hikari://clips/qa-clip-1" }));
        expect(clipOk.status).toBe(200);
        expect(clipOk.reply.result.contents[0].mimeType).toBe("video/mp4");

        const clipMissing = await send(request(13, "resources/read", { uri: "hikari://clips/absent-clip" }));
        expect(clipMissing.status).toBe(404);
        expect(clipMissing.reply.error).toEqual({
            code: McpError.invalidParams,
            message: "Resource not found",
            data: { uri: "hikari://clips/absent-clip" },
        });
    });

    test("reads hikari://fonts/active and serves structured font tool results", async () => {
        const audit = {
            document: 1,
            revision: 3,
            ok: false,
            summary: {
                stylesCount: 2,
                usedFamiliesCount: 2,
                missingFamiliesCount: 1,
                missingGlyphsCount: 1,
                fauxStylesCount: 0,
                attachedFontsCount: 1,
                unusedAttachmentsCount: 1,
            },
            usedFonts: [],
            missingFamilies: [{ family: "MissingSans", styles: ["Sign"], lineIds: [12], lineCount: 1 }],
            missingGlyphs: [{ family: "Noto Sans", codepoint: "U+3053", char: "こ", lineIds: [5], count: 1 }],
            fauxStyles: [],
            attachedFonts: [{ name: "Unused.ttf", families: ["Unused"], size: 1024, used: false }],
            unusedAttachments: [{ name: "Unused.ttf", families: ["Unused"], size: 1024 }],
        };
        const { send } = server({ "fonts.audit": audit });
        const read = await send(request(1, "resources/read", { uri: "hikari://fonts/active" }), "http:f1",
            http("resources/read", "hikari://fonts/active"));
        const contents = read.reply.result.contents[0];
        expect(contents.uri).toBe("hikari://fonts/active");
        expect(contents.mimeType).toBe("application/json");
        expect(JSON.parse(contents.text)).toEqual(audit);

        const listed = await send(request(2, "tools/list"), "http:f2", http("tools/list"), { groups: ["fonts"] });
        const auditTool = listed.reply.result.tools.find((t: { name: string }) => t.name === "fonts_audit");
        expect(auditTool.annotations).toEqual({
            readOnlyHint: true, destructiveHint: false, idempotentHint: true, openWorldHint: false,
        });
        const called = await send(request(3, "tools/call", { name: "fonts_audit", arguments: {} }), "http:f2",
            http("tools/call", "fonts_audit"), { groups: ["fonts"] });
        expect(called.reply.result.structuredContent).toEqual(audit);
        expect(matchesOutputSchema(called.reply.result.structuredContent, auditTool.outputSchema)).toBe(true);
    });

    test("reads every Line of a Document page by page at one revision", async () => {
        const all = Array.from({ length: 7001 }, (_, i) => ({ id: i + 1, row: i }));
        const { ha1, send } = server({ "lines.list": (p: { offset?: number; limit: number }) => ({ revision: 7,
            total: all.length, lines: all.slice(p.offset ?? 0, (p.offset ?? 0) + p.limit) }) });
        const { reply } = await send(request(1, "resources/read", { uri: "hikari://documents/1/lines" }), "http:r1",
            http("resources/read", "hikari://documents/1/lines"));
        const contents = reply.result.contents[0];
        expect(contents.uri).toBe("hikari://documents/1/lines");
        expect(contents.mimeType).toBe("application/json");
        const read = JSON.parse(contents.text);
        expect(read.revision).toBe(7);
        expect(read.lines.length).toBe(7001);
        expect(ha1.calls.map((c) => c.params)).toEqual([{ document: 1, limit: 5000 },
            { document: 1, offset: 5000, limit: 5000 }]);
    });

    test("filtered Lines page past the 5000 matches lines.find can return", async () => {
        const all = Array.from({ length: 12_002 }, (_, i) =>
            ({ id: i + 1, row: i + 1, style: i % 2 ? "Sign" : "Default", start: i * 10, end: i * 10 + 10 }));
        const signs = all.filter((line) => line.style === "Sign");
        const { send } = server({
            "lines.list": (p: { offset?: number; limit: number }) => ({ revision: 7, total: all.length,
                lines: all.slice(p.offset ?? 0, (p.offset ?? 0) + p.limit) }),
            "lines.find": (p: { style: string; from?: number; to?: number; limit: number }) => {
                const found = signs.filter((l) => l.end > (p.from ?? -1) && l.start < (p.to ?? Infinity));
                return { revision: 7, total: found.length, lines: found.slice(0, p.limit) };
            },
        });
        const read = async (query: string) => {
            const uri = `hikari://documents/1/lines?style=Sign&${query}`;
            const { reply } = await send(request(1, "resources/read", { uri }), "http:r1", http("resources/read", uri));
            return JSON.parse(reply.result.contents[0].text);
        };
        for (const offset of [0, 4900, 5000, 5900]) {
            const page = await read(`offset=${offset}&limit=200`);
            expect(page.total).toBe(6001);
            expect(page.lines).toEqual(signs.slice(offset, offset + 200));
        }
        const timed = await read("offset=5000&limit=10&startMs=40&endMs=110000");
        const inWindow = signs.filter((l) => l.end > 40 && l.start < 110_000);
        expect(timed.total).toBe(inWindow.length);
        expect(timed.lines).toEqual(inWindow.slice(5000, 5010));
    });

    test("a missing Document or an unknown uri is not found", async () => {
        const missingDoc = (document: number) => new RpcError(
            ErrorCode.hikariApi,
            `No open Document has id ${document}.`,
            { code: "not_found", data: { document } },
        );
        const { send } = server({
            "styles.list": (p: { document: number }) => Promise.reject(missingDoc(p.document)),
            "hss.inspect": (p: { document?: number }) => {
                if (p.document === 1) {
                    return {
                        document: 1,
                        revision: 4,
                        isHss: true,
                        source: "HikariSub Source 1\n",
                        blocks: [],
                        diagnostics: [{ severity: "warning", kind: "source", message: "Open tab warning" }],
                    };
                }
                return Promise.reject(missingDoc(p.document ?? 0));
            },
            "documents.get": (p: { document?: number }) => {
                if (p.document === 1)
                    return { document: 1, title: "open.hss", format: "hss", revision: 4 };
                return Promise.reject(missingDoc(p.document ?? 0));
            },
            "problems.list": (p: { document?: number }) => {
                if (p.document === 1)
                    return { document: 1, revision: 4, problems: [{ severity: "warning", message: "Line warning" }] };
                return Promise.reject(missingDoc(p.document ?? 0));
            },
        });

        const openDiag = await send(request(1, "resources/read", { uri: "hikari://documents/1/diagnostics" }));
        expect(openDiag.status).toBe(200);
        expect(JSON.parse(openDiag.reply.result.contents[0].text)).toEqual({
            document: 1,
            revision: 4,
            isHss: true,
            hssDiagnostics: [{ severity: "warning", kind: "source", message: "Open tab warning" }],
            problems: [{ severity: "warning", message: "Line warning" }],
        });

        for (const uri of [
            "hikari://documents/9/styles",
            "hikari://documents/9/diagnostics",
            "hikari://documents/9/hss",
            "hikari://documents/9",
            "hikari://documents/1/styles?",
            "hikari://documents/1/fonts",
            "hikari://spec/nope",
            "file:///etc/passwd",
        ]) {
            const { status, reply } = await send(request(1, "resources/read", { uri }));
            expect(status).toBe(404);
            expect(reply.error).toEqual({ code: McpError.invalidParams, message: "Resource not found", data: { uri } });
        }

        const legacyFallback = server({
            "hss.inspect": new RpcError(ErrorCode.hikariApi, "Unknown operation", { code: "unknown_operation" }),
            "documents.get": (p: { document?: number }) => Promise.reject(missingDoc(p.document ?? 0)),
            "problems.list": (p: { document?: number }) => Promise.reject(missingDoc(p.document ?? 0)),
        });
        const closedLegacy = await legacyFallback.send(request(2, "resources/read", { uri: "hikari://documents/9/diagnostics" }));
        expect(closedLegacy.status).toBe(404);
        expect(closedLegacy.reply.error).toEqual({
            code: McpError.invalidParams,
            message: "Resource not found",
            data: { uri: "hikari://documents/9/diagnostics" },
        });
    });

    test("lists and reads hikari://clips/{clipId} binary blobs and rejects traversal URIs", async () => {
        const mp4Bytes = Buffer.from([0x00, 0x00, 0x00, 0x18, 0x66, 0x74, 0x79, 0x70, 0x6d, 0x70, 0x34, 0x32]);
        const wavBytes = Buffer.from("RIFF\x24\x00\x00\x00WAVEfmt ", "binary");
        const clip = {
            clipId: "abcd1234ef567890",
            uri: "hikari://clips/abcd1234ef567890",
            mimeType: "text/plain",
            durationMs: 3000,
            bytes: mp4Bytes.length,
            data: mp4Bytes.toString("base64"),
        };
        const audioClip = {
            clipId: "1234abcd5678ef90",
            uri: "hikari://clips/1234abcd5678ef90",
            mimeType: "text/plain",
            durationMs: 1200,
            bytes: wavBytes.length,
            data: wavBytes.toString("base64"),
        };
        const byId = new Map([[clip.clipId, clip], [audioClip.clipId, audioClip]]);
        const { send } = server({
            "documents.list": { documents: [] },
            "clips.list": { clips: [clip, audioClip] },
            "clips.read": (p: { clipId: string }) => {
                const found = byId.get(p.clipId);
                if (!found)
                    throw new RpcError(ErrorCode.hikariApi, "Clip not found", { code: "not_found" });
                return found;
            },
        });
        const listed = await send(request(1, "resources/list"));
        expect(listed.reply.result.resources.map((r: { uri: string }) => r.uri)).toContain(clip.uri);
        const templates = await send(request(2, "resources/templates/list"));
        expect(templates.reply.result.resourceTemplates.map((t: { uriTemplate: string }) => t.uriTemplate))
            .toContain("hikari://clips/{clipId}");

        const read = await send(request(3, "resources/read", { uri: clip.uri }));
        expect(read.reply.result.contents).toEqual([{ uri: clip.uri, mimeType: "video/mp4", blob: clip.data }]);
        const readAudio = await send(request(31, "resources/read", { uri: audioClip.uri }));
        expect(readAudio.reply.result.contents).toEqual([{ uri: audioClip.uri, mimeType: "audio/wav", blob: audioClip.data }]);

        for (const bad of ["hikari://clips/../../etc/passwd", "hikari://clips/-badid123", "hikari://clips/short"]) {
            const rejected = await send(request(4, "resources/read", { uri: bad }));
            expect(rejected.reply.error.code).toBe(McpError.invalidParams);
        }
    });
});

describe("McpServer media/mux tools over MCP 2026-07-28 Tasks", () => {
    test("media_extract_audio and media_burn_clip emit resource_link, audio blocks, outputSchema and progress", async () => {
        const audioPayload = Buffer.from("RIFFfake").toString("base64");
        const { send, notified } = server({
            "media.extract_audio": {
                clipId: "audio123456789ab",
                uri: "hikari://clips/audio123456789ab",
                mimeType: "audio/wav",
                durationMs: 2500,
                bytes: 80000,
                format: "wav",
                data: audioPayload,
            },
            "media.burn_clip": {
                clipId: "video123456789ab",
                uri: "hikari://clips/video123456789ab",
                mimeType: "video/mp4",
                durationMs: 4000,
                bytes: 250000,
                width: 1280,
                height: 720,
                fps: 23.976,
                renderer: "vsfiltermod",
                mode: "exact",
                format: "mp4",
            },
        });

        const audioCreated = await send(request(1, "tools/call", {
            name: "media_extract_audio",
            arguments: { startMs: 0, endMs: 2500, format: "wav", inlineAudio: true },
            task: {},
        }, { progressToken: "prog-audio" }));
        const audioTaskId = audioCreated.reply.result.task.taskId;
        const audioRes = await send(request(2, "tasks/result", { taskId: audioTaskId }));
        expect(audioRes.reply.result.structuredContent).toEqual({
            clipId: "audio123456789ab",
            uri: "hikari://clips/audio123456789ab",
            mimeType: "audio/wav",
            durationMs: 2500,
            bytes: 80000,
            format: "wav",
        });
        expect(audioRes.reply.result.content).toEqual([
            { type: "text", text: expect.any(String) },
            {
                type: "resource_link",
                uri: "hikari://clips/audio123456789ab",
                name: "audio123456789ab.wav",
                title: "Extracted audio clip",
                mimeType: "audio/wav",
                size: 80000,
            },
            { type: "audio", data: audioPayload, mimeType: "audio/wav" },
        ]);
        const progressNotes = notified
            .map((n) => n.message)
            .filter((m) => m.method === "notifications/progress" && (m.params as any)?.progressToken === "prog-audio");
        expect(progressNotes.length).toBeGreaterThanOrEqual(2);

        const burnCreated = await send(request(3, "tools/call", {
            name: "media_burn_clip",
            arguments: { startMs: 0, endMs: 4000, renderer: "vsfiltermod", mode: "exact", format: "mp4" },
            task: {},
        }));
        const burnRes = await send(request(4, "tasks/result", { taskId: burnCreated.reply.result.task.taskId }));
        expect(burnRes.reply.result.structuredContent.renderer).toBe("vsfiltermod");
        expect(burnRes.reply.result.content.some((c: any) =>
            c.type === "resource_link" && c.uri === "hikari://clips/video123456789ab")).toBe(true);
    });

    test("tasks/cancel aborts in-flight mux_cut and media_burn_clip HA1 calls via AbortSignal", async () => {
        let aborted = false;
        let started!: () => void;
        const ready = new Promise<void>((resolve) => { started = resolve; });
        const { send } = server({
            "mux.cut": (_params: unknown, signal?: AbortSignal) => new Promise((_resolve, reject) => {
                started();
                signal?.addEventListener("abort", () => {
                    aborted = true;
                    reject(new RpcError(ErrorCode.requestCancelled, "cancelled"));
                }, { once: true });
            }),
        });

        const created = await send(request(1, "tools/call", {
            name: "mux_cut",
            arguments: { folder: "project", path: "clip.mkv", startMs: 0, endMs: 5000 },
            task: {},
        }));
        const taskId = created.reply.result.task.taskId;
        await ready;
        const cancelled = await send(request(2, "tasks/cancel", { taskId }));
        expect(cancelled.reply.result.status).toBe("cancelled");
        expect(aborted).toBe(true);
    });
});

describe("McpServer SEP-2640 io.modelcontextprotocol/skills", () => {
    test("lists all 9 bundled skills, verifies SHA-256 manifests and reads skill:// files", async () => {
        const { send } = server(mySkillAnswers);
        const listed = await send(request(1, "skills/list"));
        const names = listed.reply.result.skills.map((s: { name: string }) => s.name);
        expect(names).toEqual([
            "bulk-code-edit",
            "episode-swarm",
            "fonts-and-typography",
            "hss-authoring",
            "karaoke-templater",
            kMySkill.name,
            "node-editor",
            "translation",
            "typesetting",
            "video-cut-mux-burn",
        ]);

        for (const name of ["episode-swarm", "hss-authoring", "node-editor", "typesetting", kMySkill.name]) {
            const got = await send(request(2, "skills/get", { name }), "http:sk1", http("skills/get", name));
            expect(got.status).toBe(200);
            expect(got.reply.result.name).toBe(name);
            expect(got.reply.result.sha256).toMatch(/^[0-9a-f]{64}$/);
            for (const entry of got.reply.result.files as { path: string; uri: string; size: number; sha256: string }[]) {
                const read = await send(request(3, "resources/read", { uri: entry.uri }), "http:sk1", http("resources/read", entry.uri));
                expect(read.status).toBe(200);
                const content = read.reply.result.contents[0];
                expect(Buffer.byteLength(content.text, "utf8")).toBe(entry.size);
                const digest = new Bun.CryptoHasher("sha256").update(content.text).digest("hex");
                expect(digest).toBe(entry.sha256);
                expect(content._meta["hikari/grantsPermission"]).toBe(false);
            }
        }
    });

    test("strictly rejects skill:// path traversal without calling HA1 skills.read", async () => {
        const { ha1, send } = server(mySkillAnswers);
        for (const uri of [
            "skill://typesetting/../secret.md",
            "skill://typesetting/references/../../etc/passwd",
            "skill://typesetting/%2e%2e/SKILL.md",
            "skill://typesetting/references\\tags.md",
            "skill://../etc/passwd",
            "skill://typesetting//SKILL.md",
        ]) {
            const res = await send(request(1, "resources/read", { uri }));
            expect(res.status).toBe(400);
            expect(res.reply.error.code).toBe(McpError.invalidParams);
        }
        expect(ha1.calls.filter((c) => c.operation === "skills.read")).toHaveLength(0);

        const missing = await send(request(2, "skills/get", { name: "does-not-exist" }));
        expect(missing.status).toBe(404);
        expect(missing.reply.error.code).toBe(McpError.invalidParams);
    });

    test("discovers qc group lazily and serves qc_audit and document_compare with outputSchema structuredContent", async () => {
        const qcAnswer = {
            document: 1,
            revision: 3,
            inspectedLines: 2,
            totalFindings: 1,
            truncated: false,
            thresholds: {
                cpsWarning: 15, cpsError: 30, maxCpl: 43, maxLines: 2,
                flashDurationMs: 200, minDurationMs: 700, maxDurationMs: 7000,
                playResX: 1920, playResY: 1080,
            },
            summary: { bySeverity: { error: 1, warning: 0, info: 0, hint: 0 }, byCategory: { flash_duration: 1 } },
            findings: [{ lineId: 10, lineIndex: 0, severity: "error", category: "flash_duration", metric: 100, threshold: 200, detail: "Flash" }],
        };
        const { ha1, send } = server({ "qc.audit": qcAnswer });

        const initial = await send(request(1, "tools/list"));
        const initialNames = initial.reply.result.tools.map((t: { name: string }) => t.name);
        expect(initialNames).not.toContain("qc_audit");
        expect(initialNames).not.toContain("japanese_tokenize");

        const found = await send(request(2, "tools/call", { name: "search_tools", arguments: { group: "qc" } }));
        expect(found.reply.result.structuredContent.tools.map((t: { name: string }) => t.name).sort()).toEqual([
            "document_compare", "grammar_check", "japanese_tokenize", "qc_audit", "spelling_check",
        ]);

        const listed = await send(request(3, "tools/list"));
        const qcAuditTool = listed.reply.result.tools.find((t: { name: string }) => t.name === "qc_audit");
        expect(qcAuditTool.annotations).toEqual({
            readOnlyHint: true, destructiveHint: false, idempotentHint: true, openWorldHint: false,
        });

        const called = await send(request(4, "tools/call", { name: "qc_audit", arguments: { categories: ["flash_duration"] } }));
        expect(called.status).toBe(200);
        expect(called.reply.result.isError).toBeUndefined();
        expect(matchesOutputSchema(called.reply.result.structuredContent, qcAuditTool.outputSchema)).toBe(true);
        expect(ha1.calls.at(-1)?.operation).toBe("qc.audit");
    });
});
