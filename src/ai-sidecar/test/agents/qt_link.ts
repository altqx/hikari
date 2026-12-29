import { readFileSync } from "node:fs";

import { whileTurnRuns } from "../../src/agent/session";
import { McpServer } from "../../src/mcp/server";
import { ErrorCode, Method, type SessionNewParams } from "../../src/protocol";
import { Peer } from "../../src/rpc";
import { HikariApi, sessionCalls } from "../../src/sidecar";
import type { OperationName } from "../../src/tools/api.gen";
import type { HikariCalls } from "../../src/tools/toolset";

export type Answer = unknown | { error: { code: string; message: string; data?: unknown } };

export function qtLink(answers: Record<string, Answer[]>) {
    const calls: { operation: string; params?: unknown; session?: string }[] = [];
    let peer: Peer;
    const feed = (message: unknown) => peer.feed(new TextEncoder().encode(JSON.stringify(message) + "\n"));
    peer = new Peer((line) => {
        const message = JSON.parse(line) as { id?: number; method?: string;
            params: { operation: string; params?: unknown; session?: string } };
        if (message.method !== Method.apiCall)
            return;
        calls.push(message.params);
        const answer = answers[message.params.operation]?.shift();
        queueMicrotask(() => {
            if (typeof answer === "object" && answer !== null && "error" in answer) {
                const { code, message: text, data } = (answer as { error: { code: string; message: string; data?: unknown } }).error;
                feed({ jsonrpc: "2.0", id: message.id, error: { code: ErrorCode.hikariApi, message: text, data: { code, data } } });
            } else {
                feed({ jsonrpc: "2.0", id: message.id, result: answer ?? {} });
            }
        });
    }, () => {});
    return { peer, calls };
}

export const kStale = { error: { code: "stale_revision", message: "The Document changed.", data: { current: 9 } } };

export const kJoined = "You are Hikari AI.\n\nInstructions from the user's AGENTS.md:\n\nUse Oxford commas.\n\n" +
    "Instructions from this Project's AGENTS.md:\n\nKeep honorifics.";

export function fakeCalls(answers: Partial<Record<OperationName, unknown>>) {
    const calls: { operation: string; params: unknown }[] = [];
    const fake: HikariCalls = {
        call: (operation, p) => {
            if (!operation.startsWith("skills."))
                calls.push({ operation, params: p });
            const answer = answers[operation];
            return Promise.resolve((typeof answer === "function" ? answer(p) : answer) as never);
        },
    };
    return { calls, fake };
}

export const kToken = "t".repeat(64);
const servers: { stop(force?: boolean): unknown }[] = [];

export function closeServers(): void {
    for (const server of servers.splice(0))
        server.stop(true);
}

export function toolsChannel(params: SessionNewParams, fake: HikariCalls, child: ReturnType<typeof qtLink> | undefined,
    session: Parameters<typeof whileTurnRuns>[1]) {
    const mcp = new McpServer(() => whileTurnRuns(child ? sessionCalls(new HikariApi(child.peer, undefined, "t1"), params) : fake,
        session), { name: "hikarisub", title: "HikariSub", version: "test" });
    const channel = Bun.serve({ port: 0, hostname: "127.0.0.1", fetch: async (request) => {
        if (request.headers.get("authorization") !== `Bearer ${kToken}`)
            return new Response("Unauthorized", { status: 401 });
        const answer = await mcp.message("channel:t1", await request.text());
        return new Response(answer.reply ?? null, { status: answer.status });
    } });
    servers.push(channel);
    return channel;
}

export const script = (s: unknown) => [{ type: "text" as const, text: typeof s === "string" ? s : JSON.stringify(s) }];

export const logReader = (log: string) => (method: string) =>
    readFileSync(log, "utf8").split("\n").filter((l) => l.startsWith(`${method} `))
        .map((l) => JSON.parse(l.slice(method.length + 1)) as unknown);
