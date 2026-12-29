import { ErrorCode } from "../protocol";
import { RpcError } from "../rpc";
import type { DocumentsListResult, Line, NodesCatalogueResult } from "../tools/api.gen";
import type { HikariCalls } from "../tools/toolset";
import { McpError } from "./errors";
import { findSpec, kSpecDocs } from "./specs";

export interface Resource {
    uri: string;
    name: string;
    title?: string;
    description?: string;
    mimeType: string;
}

export interface ResourceTemplate {
    uriTemplate: string;
    name: string;
    title?: string;
    description?: string;
    mimeType: string;
}

export interface ResourceContents {
    uri: string;
    mimeType: string;
    text?: string;
    blob?: string;
    _meta?: Record<string, unknown>;
}

export type ClipResolver = (id: string) => Promise<ResourceContents | undefined> | ResourceContents | undefined;

type DocPart = "lines" | "styles" | "info" | "hss" | "blocks" | "diagnostics" | "selection";

const kJson = "application/json";
const kMarkdown = "text/markdown";
const kRoot = "hikari://documents";
const kClipsRoot = "hikari://clips";
const kPageSize = 5000;
const kClipIdPattern = /^[A-Za-z0-9][A-Za-z0-9._-]{0,127}$/;
const kStrictClipIdPattern = /^[a-z0-9][a-z0-9_-]{7,31}$/;

function sniffClipMimeType(base64Data: string | undefined): string | undefined {
    if (!base64Data)
        return undefined;
    const head = Buffer.from(base64Data.slice(0, 32), "base64");
    if (head.length >= 12 && head.subarray(0, 4).toString("ascii") === "RIFF"
        && head.subarray(8, 12).toString("ascii") === "WAVE")
        return "audio/wav";
    if (head.length >= 8 && head.subarray(4, 8).toString("ascii") === "ftyp")
        return "video/mp4";
    if (head.length >= 4 && head[0] === 0x1a && head[1] === 0x45 && head[2] === 0xdf && head[3] === 0xa3)
        return "video/webm";
    if (head.length >= 4 && head.subarray(0, 4).toString("ascii") === "OggS")
        return "audio/opus";
    if (head.length >= 4 && head[0] === 0x89 && head[1] === 0x50 && head[2] === 0x4e && head[3] === 0x47)
        return "image/png";
    if ((head.length >= 3 && head.subarray(0, 3).toString("ascii") === "ID3")
        || (head.length >= 2 && head[0] === 0xff && (head[1]! & 0xe0) === 0xe0))
        return "audio/mpeg";
    return undefined;
}

function resolveClipMimeType(rawMime: string | undefined, base64Data?: string): string {
    const trimmed = rawMime?.trim();
    if (trimmed && (trimmed.startsWith("video/") || trimmed.startsWith("audio/") || trimmed.startsWith("image/")))
        return trimmed;
    return sniffClipMimeType(base64Data) ?? "application/octet-stream";
}

const kParts: { part: DocPart; title: string; description: string }[] = [
    { part: "lines", title: "Lines", description: "Every Line, with its id, row and fields." },
    { part: "styles", title: "Styles", description: "The Document's styles." },
    { part: "info", title: "Script Info", description: "The Document's Script Info properties, in order." },
    { part: "hss", title: ".hss Source & Diagnostics", description: "Live .hss source, parsed blocks, and hikari-hss-compile diagnostics." },
    { part: "blocks", title: ".hss Blocks", description: "Parsed .hss blocks with stable IDs and fields." },
    { part: "diagnostics", title: "Diagnostics", description: "Live .hss compile diagnostics and Problems list items." },
    { part: "selection", title: "Selection", description: "The active Line and selected Line IDs." },
];

const kStaticWorkspaceResources: readonly Resource[] = [
    {
        uri: "hikari://document/hss",
        name: "active-document-hss",
        title: "Active Document .hss",
        description: "Active Document's live .hss source, parsed blocks, and hikari-hss-compile diagnostics.",
        mimeType: kJson,
    },
    {
        uri: "hikari://nodes/catalogue",
        name: "nodes-catalogue",
        title: "Node Effects Catalogue",
        description: "Live hikari-node-effects catalogue (including textures.image) with ports, parameters, defaults, and examples.",
        mimeType: kJson,
    },
    {
        uri: "hikari://media/active",
        name: "media-active",
        title: "Active Media",
        description: "Active video/audio path, resolution, fps, duration, streams, keyframes, and subtitle renderer.",
        mimeType: kJson,
    },
    {
        uri: "hikari://fonts/active",
        name: "fonts-active",
        title: "Active Document Fonts",
        description: "Font usage, attached fonts, and missing-font/missing-glyph counts for the active Document.",
        mimeType: kJson,
    },
    {
        uri: "hikari://app/commands",
        name: "app-commands",
        title: "Application Commands",
        description: "Live command inventory (menu, toolbar, shortcut, macro, and plugin commands).",
        mimeType: kJson,
    },
    {
        uri: "hikari://app/panels",
        name: "app-panels",
        title: "Workspace Panels",
        description: "Live workspace panel inventory (open, floating, and focused state).",
        mimeType: kJson,
    },
];

function isObject(value: unknown): value is Record<string, unknown> {
    return typeof value === "object" && value !== null && !Array.isArray(value);
}

function notFound(uri: string): RpcError {
    return new RpcError(McpError.invalidParams, "Resource not found", { uri });
}

function isHa1MissingOp(error: unknown): boolean {
    if (!(error instanceof RpcError))
        return false;
    if (error.code === ErrorCode.hikariApi && isObject(error.data)) {
        const code = error.data.code;
        return code === "unknown_operation" || code === "unavailable";
    }
    return false;
}

function isHa1NotFound(error: unknown): boolean {
    return error instanceof RpcError && error.code === ErrorCode.hikariApi && isObject(error.data)
        && (error.data.code === "not_found" || error.data.code === "not_granted");
}

function synthesizeNodeExample(node: NodesCatalogueResult["nodes"][number]): Record<string, unknown> {
    const props = isObject(node.params) && isObject(node.params.properties)
        ? (node.params.properties as Record<string, unknown>)
        : {};
    const fields: Record<string, unknown> = {};
    for (const [key, raw] of Object.entries(props)) {
        if (!isObject(raw))
            continue;
        if ("default" in raw && raw.default !== undefined)
            fields[key] = raw.default;
        else if (Array.isArray(raw.enum) && raw.enum.length > 0)
            fields[key] = raw.enum[0];
    }
    const shortId = node.id.replace(/[^A-Za-z0-9_-]/g, "_");
    return Object.keys(fields).length > 0
        ? { id: shortId, type: node.id, fields }
        : { id: shortId, type: node.id };
}

function extractInlineFontOverrides(text: string): string[] {
    const found: string[] = [];
    let drawing = false;
    for (const match of text.matchAll(/\{([^}]*)\}/g)) {
        const block = match[1] ?? "";
        for (const tag of block.split("\\").slice(1)) {
            const p = /^p(\d+)/.exec(tag);
            if (p)
                drawing = Number(p[1]) > 0;
            const fn = /^fn([^\\}]+)/.exec(tag);
            if (fn && !drawing) {
                const family = fn[1]!.trim().replace(/^@/, "");
                if (family)
                    found.push(family);
            }
        }
    }
    return found;
}

function parseOptionalInt(raw: string | null, name: string, min: number): number | undefined {
    if (raw === null || raw === "")
        return undefined;
    if (!/^-?\d+$/.test(raw))
        throw new RpcError(McpError.invalidParams, `Query parameter "${name}" must be an integer.`);
    const value = Number(raw);
    if (!Number.isSafeInteger(value) || value < min)
        throw new RpcError(McpError.invalidParams, `Query parameter "${name}" must be >= ${min}.`);
    return value;
}

/** Open Documents, live workspace state, and authoritative hikari://spec/* reference docs over MCP. */
export class Resources {
    constructor(
        private readonly api: HikariCalls,
        private readonly clipResolver?: ClipResolver,
    ) {}

    async list(): Promise<{ resources: Resource[] }> {
        const listed = await this.api.call("documents.list");
        const resources: Resource[] = [
            { uri: kRoot, name: "documents", title: "Open Documents",
                description: "The Documents open in HikariSub.", mimeType: kJson },
        ];
        for (const document of listed.documents) {
            if (document.document === undefined)
                continue;
            const base = `${kRoot}/${document.document}`;
            const title = document.title ?? `Document ${document.document}`;
            resources.push({ uri: base, name: `document-${document.document}`, title,
                description: "The Document's file, format, revision and counts.", mimeType: kJson });
            for (const { part, title: partTitle, description } of kParts)
                resources.push({ uri: `${base}/${part}`, name: `document-${document.document}-${part}`,
                    title: `${title}: ${partTitle}`, description, mimeType: kJson });
        }
        resources.push(...kStaticWorkspaceResources);
        for (const spec of kSpecDocs) {
            resources.push({
                uri: spec.uri,
                name: spec.name,
                title: spec.title,
                description: spec.description,
                mimeType: spec.mimeType,
            });
        }
        try {
            const clips = await this.api.call("clips.list");
            for (const clip of clips?.clips ?? []) {
                const mimeType = resolveClipMimeType(clip.mimeType);
                resources.push({
                    uri: clip.uri,
                    name: `clip-${clip.clipId}`,
                    title: `Clip ${clip.clipId}`,
                    description: `${mimeType} clip (${clip.durationMs} ms, ${clip.bytes} bytes).`,
                    mimeType,
                });
            }
        } catch {
            // Optional when a host doesn't expose scratch clips.
        }
        return { resources };
    }

    templates(): { resourceTemplates: ResourceTemplate[] } {
        return {
            resourceTemplates: [
                { uriTemplate: `${kRoot}/{document}`, name: "document", title: "Document",
                    description: "A Document's file, format, revision and counts.", mimeType: kJson },
                ...kParts.map(({ part, title, description }) => ({
                    uriTemplate: `${kRoot}/{document}/${part}`, name: `document-${part}`, title, description,
                    mimeType: kJson })),
                {
                    uriTemplate: `${kRoot}/{document}/lines{?offset,limit,style,startMs,endMs}`,
                    name: "document-lines-filtered",
                    title: "Filtered Lines",
                    description: "Paginated or filtered Lines by offset, limit, style, and time range (ms).",
                    mimeType: kJson,
                },
                {
                    uriTemplate: "hikari://spec/{topic}",
                    name: "spec-doc",
                    title: "HikariSub Specification",
                    description: "Authoritative markdown specification for a complex HikariSub subsystem.",
                    mimeType: kMarkdown,
                },
                {
                    uriTemplate: `${kClipsRoot}/{clipId}`,
                    name: "scratch-clip",
                    title: "Scratch Media Clip",
                    description: "Short-lived rendered QA clip or extracted audio slice in ai/clips/ (returns 404 when absent).",
                    mimeType: "application/octet-stream",
                },
                {
                    uriTemplate: "skill://{name}/{path}",
                    name: "skill-file",
                    title: "Agent Skill File",
                    description: "A file from a bundled, user, or project Agent Skill (SEP-2640).",
                    mimeType: kMarkdown,
                },
            ],
        };
    }

    async read(uri: string): Promise<{ contents: ResourceContents[] }> {
        const specMatch = /^hikari:\/\/spec\/([a-z0-9-]+)$/.exec(uri);
        if (specMatch) {
            const spec = findSpec(specMatch[1]!);
            if (!spec)
                throw notFound(uri);
            return { contents: [{ uri, mimeType: spec.mimeType, text: spec.text }] };
        }

        const clipMatch = /^hikari:\/\/clips\/(.+)$/.exec(uri);
        if (clipMatch) {
            const id = clipMatch[1]!;
            if (this.clipResolver) {
                if (!kClipIdPattern.test(id) || id.includes(".."))
                    throw notFound(uri);
                const clip = await this.clipResolver(id);
                if (!clip)
                    throw notFound(uri);
                const mimeType = resolveClipMimeType(clip.mimeType, clip.blob);
                return { contents: [{ ...clip, uri, mimeType }] };
            }
            if (!kStrictClipIdPattern.test(id))
                throw notFound(uri);
            try {
                const clip = await this.api.call("clips.read", { clipId: id });
                const mimeType = resolveClipMimeType(clip.mimeType, clip.data);
                return { contents: [{ uri, mimeType, blob: clip.data }] };
            } catch (error) {
                const code = error instanceof RpcError && error.code === ErrorCode.hikariApi
                    && typeof error.data === "object" && error.data !== null
                    ? (error.data as { code?: unknown }).code
                    : undefined;
                if (code === "not_found" || code === "invalid_params" || code === "not_granted")
                    throw notFound(uri);
                throw error;
            }
        }

        if (uri === "hikari://document/hss")
            return this.jsonResult(uri, await this.hssInspect(undefined, uri));
        if (uri === "hikari://nodes/catalogue")
            return this.jsonResult(uri, await this.nodesCatalogue());
        if (uri === "hikari://media/active")
            return this.jsonResult(uri, await this.mediaActive());
        if (uri === "hikari://fonts/active")
            return this.jsonResult(uri, await this.fontsActive(uri));
        if (uri === "hikari://app/commands")
            return this.jsonResult(uri, await this.api.call("commands.list", {}));
        if (uri === "hikari://app/panels")
            return this.jsonResult(uri, await this.api.call("panels.list"));

        const queryIdx = uri.indexOf("?");
        const baseUri = queryIdx >= 0 ? uri.slice(0, queryIdx) : uri;
        const queryString = queryIdx >= 0 ? uri.slice(queryIdx + 1) : "";

        const match = /^hikari:\/\/documents(?:\/(\d{1,15})(?:\/(lines|styles|info|hss|blocks|diagnostics|selection))?)?$/.exec(baseUri);
        if (!match)
            throw notFound(uri);
        const document = match[1] === undefined ? undefined : Number(match[1]);
        const part = match[2] as DocPart | undefined;
        if (queryIdx >= 0 && part !== "lines")
            throw notFound(uri);
        try {
            const value = await this.documentValue(document, part, queryString, uri);
            return this.jsonResult(uri, value);
        } catch (error) {
            if (isHa1NotFound(error))
                throw notFound(uri);
            throw error;
        }
    }

    private jsonResult(uri: string, value: unknown): { contents: ResourceContents[] } {
        return { contents: [{ uri, mimeType: kJson, text: JSON.stringify(value) }] };
    }

    private async documentValue(document: number | undefined, part: DocPart | undefined, queryString: string, uri: string): Promise<unknown> {
        if (document === undefined)
            return this.api.call("documents.list") as Promise<DocumentsListResult>;
        switch (part) {
        case undefined: return this.api.call("documents.get", { document });
        case "lines": return queryString ? this.filteredLines(document, queryString) : this.lines(document);
        case "styles": return this.api.call("styles.list", { document });
        case "info": return this.api.call("info.list", { document });
        case "hss": return this.hssInspect(document, uri);
        case "blocks": return this.api.call("blocks.list", { document });
        case "diagnostics": return this.diagnostics(document, uri);
        case "selection": return this.api.call("selection.get", { document });
        }
    }

    private async hssInspect(document: number | undefined, uri: string): Promise<unknown> {
        const params = document === undefined ? {} : { document };
        try {
            const res = await this.api.call("hss.inspect", params);
            if (res !== undefined)
                return res;
        } catch (error) {
            if (isHa1NotFound(error))
                throw notFound(uri);
            if (!isHa1MissingOp(error))
                throw error;
        }
        try {
            const doc = await this.api.call("documents.get", params);
            if (!isObject(doc))
                throw notFound(uri);
            const blocksRes = await this.api.call("blocks.list", params).catch((error) => {
                if (isHa1NotFound(error))
                    throw notFound(uri);
                if (isHa1MissingOp(error))
                    return { blocks: [] };
                throw error;
            });
            const problemsRes = await this.api.call("problems.list", params).catch((error) => {
                if (isHa1NotFound(error))
                    throw notFound(uri);
                if (isHa1MissingOp(error))
                    return { problems: [] };
                throw error;
            });
            return {
                document: doc.document,
                revision: doc.revision,
                isHss: doc.format === "hss",
                source: null,
                blocks: blocksRes?.blocks ?? [],
                diagnostics: (problemsRes?.problems ?? []).map((p) => ({
                    severity: p.severity === "error" ? "error" : "warning",
                    kind: p.source?.kind ?? "problem",
                    message: p.message,
                })),
            };
        } catch (error) {
            if (isHa1NotFound(error))
                throw notFound(uri);
            throw error;
        }
    }

    private async problemsList(document: number, uri: string): Promise<{ revision?: number; problems?: unknown[] }> {
        try {
            return await this.api.call("problems.list", { document }) ?? { revision: undefined, problems: [] };
        } catch (error) {
            if (isHa1NotFound(error))
                throw notFound(uri);
            if (isHa1MissingOp(error))
                return { revision: undefined, problems: [] };
            throw error;
        }
    }

    private async diagnostics(document: number, uri: string): Promise<unknown> {
        const [hss, problems] = await Promise.all([
            this.hssInspect(document, uri),
            this.problemsList(document, uri),
        ]);
        const hssObj = isObject(hss) ? hss : undefined;
        return {
            document,
            revision: hssObj?.revision ?? problems?.revision ?? 0,
            isHss: Boolean(hssObj?.isHss),
            hssDiagnostics: Array.isArray(hssObj?.diagnostics) ? hssObj.diagnostics : [],
            problems: problems?.problems ?? [],
        };
    }

    private async nodesCatalogue(): Promise<unknown> {
        const raw = await this.api.call("nodes.catalogue", {});
        const nodes = (raw?.nodes ?? []).map((node) => ({
            ...node,
            example: synthesizeNodeExample(node),
        }));
        const categories = [...new Set(nodes.map((n) => n.category))].sort();
        return {
            format: 1,
            count: nodes.length,
            categories,
            portCompatibility: {
                numericInterchangeable: ["Number", "Time", "Alpha"],
                strictSelfOnly: ["Text", "Colour", "Point", "Tags", "Drawing", "Bool", "Units", "Texture"],
            },
            nodes,
        };
    }

    private async mediaActive(): Promise<unknown> {
        try {
            const active = await this.api.call("media.active", {});
            if (active !== undefined)
                return active;
        } catch (error) {
            if (!isHa1MissingOp(error))
                throw error;
        }
        const [video, audio] = await Promise.all([
            this.api.call("video.info").catch(() => ({ open: false })),
            this.api.call("audio.info").catch(() => ({ open: false })),
        ]);
        const streams: { index: number; kind: string }[] = [];
        if (video?.open)
            streams.push({ index: 0, kind: "video" });
        if (audio?.open)
            streams.push({ index: streams.length, kind: "audio" });
        return {
            video: { ...(video ?? { open: false }), streams },
            audio: audio ?? { open: false },
        };
    }

    private async fontsActive(uri: string): Promise<unknown> {
        try {
            const audit = await this.api.call("fonts.audit", {});
            if (audit !== undefined)
                return audit;
        } catch (error) {
            if (isHa1NotFound(error))
                throw notFound(uri);
            if (!isHa1MissingOp(error))
                throw error;
        }
        let doc: Awaited<ReturnType<HikariCalls["call"]>> | undefined;
        try {
            doc = await this.api.call("documents.get", {});
        } catch (error) {
            if (isHa1NotFound(error))
                throw notFound(uri);
            throw error;
        }
        const document = isObject(doc) && typeof doc.document === "number" ? doc.document : undefined;
        const params = document === undefined ? {} : { document };
        const [stylesRes, linesRes, hssRes] = await Promise.all([
            this.api.call("styles.list", params),
            this.api.call("lines.list", { ...params, limit: kPageSize }).catch((error) => {
                if (isHa1NotFound(error))
                    throw notFound(uri);
                if (isHa1MissingOp(error))
                    return { lines: [] };
                throw error;
            }),
            this.api.call("hss.inspect", params).catch((error) => {
                if (isHa1NotFound(error))
                    throw notFound(uri);
                if (isHa1MissingOp(error))
                    return undefined;
                throw error;
            }),
        ]);

        const byFamily = new Map<string, { family: string; styles: Set<string>; inlineLineCount: number }>();
        const ensure = (family: string) => {
            const clean = family.trim().replace(/^@/, "");
            let entry = byFamily.get(clean);
            if (!entry) {
                entry = { family: clean, styles: new Set(), inlineLineCount: 0 };
                byFamily.set(clean, entry);
            }
            return entry;
        };

        for (const style of stylesRes?.styles ?? []) {
            if (style.fontname)
                ensure(style.fontname).styles.add(style.name);
        }
        for (const line of linesRes?.lines ?? []) {
            if (line.comment || !line.text)
                continue;
            const seenInLine = new Set(extractInlineFontOverrides(line.text));
            for (const fam of seenInLine)
                ensure(fam).inlineLineCount += 1;
        }

        const attachedFiles: { path: string; sha256?: string }[] = [];
        if (isObject(hssRes) && typeof hssRes.source === "string") {
            for (const rawLine of hssRes.source.split("\n")) {
                if (rawLine.startsWith("[") || rawLine.startsWith("@"))
                    break;
                const m = /^font-file:\s+(\S+)(?:\s+([0-9a-f]{64}))?$/.exec(rawLine.trim());
                if (m)
                    attachedFiles.push({ path: m[1]!, ...(m[2] ? { sha256: m[2] } : {}) });
            }
        }

        const fonts = [...byFamily.values()]
            .sort((a, b) => a.family.localeCompare(b.family))
            .map((entry) => ({
                family: entry.family,
                styles: [...entry.styles].sort(),
                inlineLineCount: entry.inlineLineCount,
            }));

        return {
            document,
            revision: stylesRes?.revision ?? 0,
            fonts,
            attachedFiles,
        };
    }

    private async filteredLines(document: number, queryString: string): Promise<unknown> {
        const search = new URLSearchParams(queryString);
        const offset = parseOptionalInt(search.get("offset"), "offset", 0) ?? 0;
        const limit = parseOptionalInt(search.get("limit"), "limit", 1) ?? 500;
        const startMs = parseOptionalInt(search.get("startMs"), "startMs", 0);
        const endMs = parseOptionalInt(search.get("endMs"), "endMs", 0);
        const style = search.get("style") || undefined;

        if (style === undefined && startMs === undefined && endMs === undefined) {
            const page = await this.api.call("lines.list", { document, offset, limit: Math.min(limit, kPageSize) });
            return { document, revision: page.revision, total: page.total, offset, limit, lines: page.lines };
        }
        const found = await this.api.call("lines.find", {
            document,
            ...(style !== undefined ? { style } : {}),
            ...(startMs !== undefined ? { from: startMs } : {}),
            ...(endMs !== undefined ? { to: endMs } : {}),
            limit: Math.min(offset + limit, kPageSize),
        });
        if (offset + limit > kPageSize && (found.total ?? 0) > kPageSize) {
            const all = await this.lines(document);
            const matches = all.lines.filter((line) => (style === undefined || line.style === style)
                && (startMs === undefined || line.end! > startMs) && (endMs === undefined || line.start! < endMs));
            return { document, revision: all.revision, total: matches.length, offset, limit,
                lines: matches.slice(offset, offset + Math.min(limit, kPageSize)) };
        }
        return {
            document,
            revision: found.revision,
            total: found.total,
            offset,
            limit,
            lines: found.lines.slice(offset, offset + limit),
        };
    }

    /** Every Line at one revision; HA1 answers at most 5000 at a time. */
    private async lines(document: number): Promise<{ document: number; revision: number; lines: Line[] }> {
        for (let attempt = 0; attempt < 3; ++attempt) {
            const first = await this.api.call("lines.list", { document, limit: kPageSize });
            const lines = [...first.lines];
            let changed = false;
            while (!changed && first.total !== undefined && lines.length < first.total) {
                const page = await this.api.call("lines.list", { document, offset: lines.length, limit: kPageSize });
                changed = page.revision !== first.revision || page.lines.length === 0;
                lines.push(...page.lines);
            }
            if (!changed)
                return { document, revision: first.revision, lines };
        }
        throw new RpcError(McpError.internalError, "The Document kept changing while it was read; read it again.");
    }
}
