import { kErrorKinds, kPresets, kReasoningEfforts, kSearchServices, kWires } from "./types";

/** The subset of JSON Schema the protocol uses; `validate` understands exactly this. */
export type Schema =
    | { type: "string"; enum?: readonly string[] }
    | { type: "number" | "integer" | "boolean" }
    | { type: "array"; items: Schema }
    | { type: "object"; properties: Record<string, Schema>; required?: readonly string[] }
    | { oneOf: readonly Schema[] }
    | { const: string };

const string = { type: "string" } as const;
const integer = { type: "integer" } as const;
const number = { type: "number" } as const;
const boolean = { type: "boolean" } as const;

function object(properties: Record<string, Schema>, required: readonly string[] = Object.keys(properties)): Schema {
    return { type: "object", properties, required };
}

const providerState = object({ type: { const: "providerState" }, wire: { type: "string", enum: kWires }, json: string });
const toolCall = object({ type: { const: "toolCall" }, id: string, name: string, argumentsJson: string, signature: string },
    ["type", "id", "name", "argumentsJson"]);
const fallbackFrame = object({ timestampMs: number, mediaType: string, base64: string });
const audioPart = object({
    type: { const: "audio" },
    data: string,
    fileHandle: string,
    mimeType: string,
    durationMs: number,
    fileId: string,
    fileUri: string,
    audioPeaksSummary: string,
}, ["type", "mimeType"]);
const videoPart = object({
    type: { const: "video" },
    data: string,
    fileHandle: string,
    mimeType: string,
    startOffset: { oneOf: [string, number] },
    endOffset: { oneOf: [string, number] },
    fps: number,
    mediaResolution: { type: "string", enum: ["low", "medium", "high"] },
    durationMs: number,
    videoId: string,
    execution: { type: "string", enum: ["client", "server"] },
    fileId: string,
    fileUri: string,
    burned: boolean,
    document: integer,
    line: integer,
    fallbackFrames: { type: "array", items: fallbackFrame },
    audioPeaksSummary: string,
}, ["type", "mimeType"]);
const videoReadCall = object({
    type: { const: "videoReadCall" },
    id: string,
    callId: string,
    execution: { type: "string", enum: ["client", "server"] },
    videoId: string,
    fileId: string,
    startSeconds: number,
    endSeconds: number,
    modalities: { type: "array", items: { type: "string", enum: ["frames", "audio"] } },
    frames: object({
        fps: number,
        crop: object({ x: number, y: number, width: number, height: number }),
        size: object({ width: number, height: number }),
    }, ["fps"]),
}, ["type", "id", "callId", "execution", "startSeconds", "endSeconds", "modalities"]);
const videoReadOutput = object({
    type: { const: "videoReadOutput" },
    callId: string,
    execution: { type: "string", enum: ["client", "server"] },
    frames: { type: "array", items: object({ timestampSeconds: number, imageUrl: string }) },
    audio: object({ startSeconds: number, audioUrl: string }),
    error: string,
}, ["type", "callId", "execution"]);
const part: Schema = {
    oneOf: [
        object({ type: { const: "text" }, text: string }),
        object({ type: { const: "image" }, mediaType: string, base64: string }),
        audioPart,
        videoPart,
        toolCall,
        object({ type: { const: "toolResult" }, callId: string, content: string, isError: boolean },
            ["type", "callId", "content"]),
        videoReadCall,
        videoReadOutput,
        providerState,
    ],
};
const usage = object({
    inputTokens: integer, outputTokens: integer, cachedInputTokens: integer, cacheWriteTokens: integer,
    cacheWriteHourTokens: integer, reportedCost: number,
}, ["inputTokens", "outputTokens", "cachedInputTokens", "cacheWriteTokens", "cacheWriteHourTokens"]);

export const kRequestSchema = object({
    model: string,
    system: string,
    messages: { type: "array", items: object({ author: { type: "string", enum: ["user", "assistant"] }, parts: { type: "array", items: part } }) },
    tools: { type: "array", items: object({ name: string, description: string, parametersJson: string }) },
    context: string,
    cacheKey: string,
    cacheLifetime: { type: "string", enum: ["minutes", "hour"] },
    explicitCache: boolean,
    caching: boolean,
    maxOutputTokens: integer,
    webSearch: boolean,
    reasoningEffort: { type: "string", enum: kReasoningEfforts },
}, ["model", "messages"]);

const citation = object({ index: integer, url: string, title: string, quote: string, start: integer, end: integer },
    ["index", "url", "title"]);

export const kSchemas = {
    providersSetParams: object({
        providers: {
            type: "array",
            items: object({ id: string, preset: { type: "string", enum: kPresets }, wire: { type: "string", enum: kWires }, baseUrl: string }),
        },
        searchService: { type: "string", enum: kSearchServices },
    }, ["providers"]),
    completeParams: object({ stream: integer, providerId: string, request: kRequestSchema },
        ["stream", "providerId", "request"]),
    modelsListParams: object({ providerId: string }, ["providerId"]),
    conversationEndParams: object({ providerId: string, cacheKey: string }, ["providerId", "cacheKey"]),
    searchTestParams: object({ service: { type: "string", enum: kSearchServices } }),
    finished: object({
        reason: { type: "string", enum: ["end", "toolUse", "maxTokens", "refused"] },
        text: string,
        toolCalls: { type: "array", items: toolCall },
        videoReadCalls: { type: "array", items: videoReadCall },
        usage,
        citations: { type: "array", items: citation },
        searchSuggestions: string,
        providerState,
    }, ["reason", "text", "toolCalls", "usage"]),
    updateParams: object({
        stream: integer,
        update: {
            oneOf: [
                object({ kind: { const: "text" }, text: string }),
                object({ kind: { const: "toolCall" }, index: integer, id: string, name: string }),
                object({ kind: { const: "toolArguments" }, index: integer, delta: string }),
                object({ kind: { const: "usage" }, usage }),
                object({ kind: { const: "citation" }, citation }),
            ],
        },
    }),
    errorData: object({ kind: { type: "string", enum: kErrorKinds }, httpStatus: integer, detail: string }),
    modelsListResult: object({
        models: {
            type: "array",
            items: object({
                id: string,
                name: string,
                capabilities: object({
                    tools: boolean,
                    vision: boolean,
                    video: boolean,
                    audio: boolean,
                    reasoning: boolean,
                    fast: boolean,
                }, ["tools", "vision", "video"]),
                price: object({ input: number, output: number, cachedInput: number, cacheWrite: number, cacheWriteHour: number },
                    ["input", "output"]),
                contextTokens: integer,
            }, ["id", "name"]),
        },
    }),
} as const;

/** The first place `value` breaks `schema`, as a path and a reason, or undefined when it fits. */
export function validate(schema: Schema, value: unknown, path = "$"): string | undefined {
    if ("const" in schema)
        return value === schema.const ? undefined : `${path} must be "${schema.const}"`;
    if ("oneOf" in schema)
        return schema.oneOf.some((s) => validate(s, value, path) === undefined) ? undefined : `${path} matches no variant`;
    switch (schema.type) {
    case "string":
        if (typeof value !== "string")
            return `${path} must be a string`;
        return schema.enum && !schema.enum.includes(value) ? `${path} must be one of ${schema.enum.join(", ")}` : undefined;
    case "integer":
        return Number.isInteger(value) ? undefined : `${path} must be an integer`;
    case "number":
        return typeof value === "number" && Number.isFinite(value) ? undefined : `${path} must be a number`;
    case "boolean":
        return typeof value === "boolean" ? undefined : `${path} must be a boolean`;
    case "array":
        if (!Array.isArray(value))
            return `${path} must be an array`;
        for (const [i, item] of value.entries()) {
            const broken = validate(schema.items, item, `${path}[${i}]`);
            if (broken)
                return broken;
        }
        return undefined;
    case "object": {
        if (typeof value !== "object" || value === null || Array.isArray(value))
            return `${path} must be an object`;
        const record = value as Record<string, unknown>;
        for (const name of schema.required ?? [])
            if (record[name] === undefined)
                return `${path}.${name} is missing`;
        for (const [name, child] of Object.entries(schema.properties)) {
            if (record[name] === undefined)
                continue;
            const broken = validate(child, record[name], `${path}.${name}`);
            if (broken)
                return broken;
        }
        return undefined;
    }
    }
}
