import { ErrorCode, type Scope } from "../protocol";
import { RpcError } from "../rpc";
import type { LineFieldName, SwarmScope } from "../swarm/types";
import type { OperationName, Operations } from "../tools/api.gen";
import type { HikariCalls } from "../tools/toolset";

type Line = Record<string, unknown> & { id: number };

const kLeasableFields: readonly string[] = ["text", "translation", "style", "start", "end", "tags", "layer", "actor",
    "effect", "comment", "margins", "unconfirmed"] satisfies LineFieldName[];

interface OwnLines {
    document: number;
    owns: (line: number) => boolean;
    /** The Line fields the session writes; others may change under it. */
    fields?: readonly string[];
    mayInsert?: boolean;
}

const kReads = new Set<string>(["lines.get", "lines.list", "lines.find"]);

function isObject(value: unknown): value is Record<string, unknown> {
    return typeof value === "object" && value !== null && !Array.isArray(value);
}

function isStale(error: unknown): boolean {
    return error instanceof RpcError && error.code === ErrorCode.hikariApi && isObject(error.data)
        && error.data.code === "stale_revision";
}

function editedLines(edits: unknown, mayInsert = false): number[] | undefined {
    if (!Array.isArray(edits) || edits.length === 0)
        return undefined;
    const ids: number[] = [];
    for (const edit of edits) {
        if (mayInsert && isObject(edit) && edit.op === "insert_line")
            continue;
        if (!isObject(edit) || typeof edit.line !== "number")
            return undefined;
        ids.push(edit.line);
    }
    return ids;
}

function ownLines(scope: Scope): OwnLines | undefined {
    const lines = scope.lines && new Set(scope.lines);
    return lines && { document: scope.document, owns: (line) => lines.has(line) };
}

function leasedLines(scope: SwarmScope): OwnLines | undefined {
    if (scope.kind === "signBlock")
        return { document: scope.document, owns: () => true, mayInsert: true };
    if (scope.kind !== "lineField")
        return undefined;
    const { document, lines, lineRange, fields } = scope;
    const isWhole = !lines?.length && !lineRange;
    const owns = (line: number) => isWhole || lines?.includes(line) === true
        || (lineRange !== undefined && line >= lineRange[0] && line <= lineRange[1]);
    return { document, owns, fields };
}

function same(read: Line, now: Line, own?: readonly string[]): boolean {
    const isOthers = (key: string) => {
        const field = key.startsWith("margin") ? "margins" : key;
        return own !== undefined && kLeasableFields.includes(field) && !own.includes(field);
    };
    return Object.keys(read).every((key) => key === "row" || isOthers(key)
        || JSON.stringify(read[key]) === JSON.stringify(now[key]));
}

/**
 * A sub-agent's calls: a `document.apply` that fails with `stale_revision` runs once more against the new revision
 * when every Line it edits still reads as the sub-agent last read it. Only edits of scoped Lines qualify.
 */
export function retryingStaleInScope(calls: HikariCalls, scope: Scope | SwarmScope): HikariCalls {
    const own = "kind" in scope ? leasedLines(scope) : ownLines(scope);
    if (!own)
        return calls;
    const read = new Map<number, Line>();
    const ours = (params: unknown) => {
        const document = isObject(params) ? params.document : undefined;
        return document === undefined || document === own.document;
    };
    const remember = (result: unknown) => {
        if (isObject(result) && Array.isArray(result.lines))
            for (const line of result.lines)
                if (isObject(line) && typeof line.id === "number")
                    read.set(line.id, line as Line);
    };
    const unchanged = async (ids: number[], document: unknown, signal?: AbortSignal): Promise<number | undefined> => {
        const fields = [...new Set(ids.flatMap((id) => Object.keys(read.get(id)!)))].filter((k) => k !== "id" && k !== "row");
        const params: Record<string, unknown> = { ids, fields };
        if (document !== undefined)
            params.document = document;
        const now = await calls.call("lines.get", params as never, signal) as { revision: number; lines: Line[] };
        const byId = new Map(now.lines.map((line) => [line.id, line]));
        return ids.every((id) => byId.has(id) && same(read.get(id)!, byId.get(id)!, own.fields)) ? now.revision : undefined;
    };
    return {
        async call<O extends OperationName>(operation: O, params?: Operations[O]["params"], signal?: AbortSignal) {
            try {
                const result = await calls.call(operation, params, signal);
                if (kReads.has(operation) && ours(params))
                    remember(result);
                return result;
            } catch (error) {
                if (operation !== "document.apply" || !isStale(error) || !ours(params))
                    throw error;
                const p = params as Record<string, unknown>;
                const ids = editedLines(p.edits, own.mayInsert);
                if (!ids || !ids.every((id) => own.owns(id) && read.has(id)))
                    throw error;
                const revision = await unchanged(ids, p.document, signal).catch(() => undefined);
                if (revision === undefined)
                    throw error;
                return calls.call(operation, { ...p, revision } as never, signal);
            }
        },
    };
}
