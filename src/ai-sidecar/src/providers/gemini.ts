
import { sendRelayRequest, uploadRawFileHandle } from "../http";
import { prefixTexts, sortedTools, usage } from "./cache";
import { geminiModels } from "./catalogue";
import { type Client, type ClientOptions, messageInside } from "./client";
import { argumentsObject, schemaObject } from "./collector";
import type { Collector, Placement } from "./collector";
import { kindOfStatus, ProviderError } from "./errors";
import { kKeyPlaceholder } from "./relay";
import { sdk } from "./sdks";
import { nativeSearch, providerState } from "./search";
import type { AudioPart, MediaResolution, ReasoningEffort, Request, StopReason, VideoPart } from "./types";

type Json = Record<string, unknown>;

export const kGeminiInlineMaxBytes = 20 * 1024 * 1024;
const kGeminiPollIntervalMs = 1_000;
const kGeminiPollTimeoutMs = 120_000;
const kGeminiDeleteTimeoutMs = 10_000;
const kGeminiFileNamePattern = /^files\/[A-Za-z0-9._-]+$/;

const kMediaResolutionLevels: Record<MediaResolution, string> = {
    low: "MEDIA_RESOLUTION_LOW",
    medium: "MEDIA_RESOLUTION_MEDIUM",
    high: "MEDIA_RESOLUTION_HIGH",
};

const kThinkingBudgets: Record<ReasoningEffort, number> = { low: 1024, medium: 8192, high: 24576 };

/** Gemini 2.5 takes a token budget, and Gemini 3 and later a level, of which Gemini 3 Pro has no medium. */
function thinkingConfig(model: string, effort: ReasoningEffort | undefined): Json | undefined {
    const version = Number(/^gemini-(\d+(?:\.\d+)?)/.exec(model)?.[1] ?? 0);
    if (!effort || version < 2.5 || (effort === "medium" && model.startsWith("gemini-3-pro")))
        return undefined;
    return version < 3 ? { thinkingBudget: kThinkingBudgets[effort] } : { thinkingLevel: effort.toUpperCase() };
}

const kRefused = new Set([
    "SAFETY", "RECITATION", "LANGUAGE", "BLOCKLIST", "PROHIBITED_CONTENT", "SPII", "IMAGE_SAFETY",
    "IMAGE_PROHIBITED_CONTENT", "IMAGE_RECITATION", "ESCALATION",
]);
const kMalformed = new Set(["MALFORMED_FUNCTION_CALL", "UNEXPECTED_TOOL_CALL", "TOO_MANY_TOOL_CALLS", "MALFORMED_RESPONSE"]);

function hasRawDotSegmentsOrBackslash(rawUrl: string): boolean {
    const schemeEnd = rawUrl.indexOf("://");
    if (schemeEnd < 0)
        return true;
    const afterScheme = rawUrl.slice(schemeEnd + 3);
    const slashIdx = afterScheme.search(/[\\/]/);
    const pathAndMore = slashIdx >= 0 ? afterScheme.slice(slashIdx) : "/";
    const endIdx = pathAndMore.search(/[?#]/);
    const rawPath = endIdx >= 0 ? pathAndMore.slice(0, endIdx) : pathAndMore;
    let decoded = rawPath;
    try {
        decoded = decodeURIComponent(rawPath);
    } catch {
        return true;
    }
    return rawPath.includes("\\")
        || decoded.includes("\\")
        || decoded.includes("/../")
        || decoded.endsWith("/..")
        || decoded.includes("/./")
        || decoded.endsWith("/.");
}

function validateGeminiUploadUrl(uploadUrl: string, baseUrl: string, startUrl: string): string {
    if (hasRawDotSegmentsOrBackslash(uploadUrl))
        throw new ProviderError("rejected", "Gemini File API returned an unsafe upload URL");
    let parsed: URL;
    let base: URL;
    let start: URL;
    try {
        parsed = new URL(uploadUrl);
        base = new URL(baseUrl);
        start = new URL(startUrl);
    } catch {
        throw new ProviderError("rejected", "Gemini File API returned a malformed upload URL");
    }
    if (parsed.protocol !== base.protocol || parsed.origin !== base.origin)
        throw new ProviderError("rejected", "Gemini File API upload URL origin mismatch");
    if (parsed.username || parsed.password)
        throw new ProviderError("rejected", "Gemini File API upload URL must not carry credentials");
    const prefix = start.pathname.replace(/\/+$/, "");
    const path = parsed.pathname;
    if (path !== prefix && !path.startsWith(`${prefix}/`))
        throw new ProviderError("rejected", "Gemini File API upload URL escapes files endpoint");
    return parsed.toString();
}

function validateGeminiFileName(name: string): string {
    if (!kGeminiFileNamePattern.test(name) || name.includes(".."))
        throw new ProviderError("malformed", "Gemini File API returned an invalid file name");
    return name;
}

function durationString(value: string | number | undefined): string | undefined {
    if (value === undefined)
        return undefined;
    if (typeof value === "number")
        return Number.isFinite(value) && value >= 0 ? `${value}s` : undefined;
    const trimmed = value.trim();
    if (!trimmed)
        return undefined;
    return trimmed.endsWith("s") ? trimmed : `${trimmed}s`;
}

function videoMetadataOf(part: VideoPart): Json | undefined {
    const startOffset = durationString(part.startOffset);
    const endOffset = durationString(part.endOffset);
    const fps = typeof part.fps === "number" && Number.isFinite(part.fps) && part.fps > 0 ? part.fps : undefined;
    if (startOffset === undefined && endOffset === undefined && fps === undefined)
        return undefined;
    return {
        ...(startOffset !== undefined ? { startOffset } : {}),
        ...(endOffset !== undefined ? { endOffset } : {}),
        ...(fps !== undefined ? { fps } : {}),
    };
}

function defaultSleep(ms: number, signal?: AbortSignal): Promise<void> {
    if (signal?.aborted)
        return Promise.reject(signal.reason ?? new ProviderError("cancelled"));
    return new Promise((resolve, reject) => {
        const timer = setTimeout(() => {
            signal?.removeEventListener("abort", onAbort);
            resolve();
        }, ms);
        const onAbort = () => {
            clearTimeout(timer);
            reject(signal?.reason ?? new ProviderError("cancelled"));
        };
        signal?.addEventListener("abort", onAbort, { once: true });
    });
}

function uploadEndpoint(baseUrl: string): string {
    const parsed = new URL(baseUrl);
    const cleanPath = parsed.pathname.replace(/^\/+|\/+$/g, "");
    parsed.pathname = cleanPath ? `/upload/${cleanPath}/files` : "/upload/files";
    parsed.search = "";
    parsed.hash = "";
    return parsed.toString();
}

interface UploadedGeminiFile {
    name: string;
    uri: string;
}

async function uploadGeminiMedia(
    options: ClientOptions,
    part: AudioPart | VideoPart,
    signal: AbortSignal,
    uploadedFiles: string[],
): Promise<UploadedGeminiFile> {
    const startUrl = uploadEndpoint(options.config.baseUrl);
    const displayName = part.fileHandle ?? `hikari-${part.type}`;
    const startHeaders: [string, string][] = [
        ["x-goog-api-key", kKeyPlaceholder],
        ["x-goog-upload-protocol", "resumable"],
        ["x-goog-upload-command", "start"],
        ["x-goog-upload-header-content-type", part.mimeType],
        ["content-type", "application/json"],
    ];
    const startBody = new TextEncoder().encode(JSON.stringify({ file: { display_name: displayName } }));

    let rawUploadUrl: string | null = null;
    if (options.relay && options.target) {
        const started = await sendRelayRequest(options.relay, {
            target: options.target,
            method: "POST",
            url: startUrl,
            headers: startHeaders,
            body: startBody,
        }, signal);
        rawUploadUrl = started.headers.get("x-goog-upload-url");
    } else {
        const started = await options.fetch(startUrl, {
            method: "POST",
            headers: Object.fromEntries(startHeaders),
            body: startBody,
            signal,
        });
        rawUploadUrl = started.headers.get("x-goog-upload-url");
    }
    if (!rawUploadUrl)
        throw new ProviderError("malformed", "Gemini File API did not return x-goog-upload-url");
    const uploadUrl = validateGeminiUploadUrl(rawUploadUrl, options.config.baseUrl, startUrl);

    const uploadHeaders: [string, string][] = [
        ["x-goog-api-key", kKeyPlaceholder],
        ["x-goog-upload-offset", "0"],
        ["x-goog-upload-command", "upload, finalize"],
        ["content-type", part.mimeType],
    ];
    let uploadText: string;
    if (part.fileHandle) {
        if (!options.relay || !options.target)
            throw new ProviderError("rejected", "fileHandle upload requires an active relay target");
        const uploaded = await uploadRawFileHandle(options.relay, {
            target: options.target,
            method: "POST",
            url: uploadUrl,
            headers: uploadHeaders,
            fileHandle: part.fileHandle,
        }, signal);
        uploadText = uploaded.text;
    } else if (part.data) {
        const bytes = new Uint8Array(Buffer.from(part.data, "base64"));
        if (options.relay && options.target) {
            const uploaded = await sendRelayRequest(options.relay, {
                target: options.target,
                method: "POST",
                url: uploadUrl,
                headers: uploadHeaders,
                body: bytes,
            }, signal);
            uploadText = uploaded.text;
        } else {
            const uploaded = await options.fetch(uploadUrl, {
                method: "POST",
                headers: Object.fromEntries(uploadHeaders),
                body: bytes,
                signal,
            });
            uploadText = await uploaded.text();
        }
    } else {
        throw new ProviderError("rejected", `Gemini ${part.type} part needs data, fileHandle, or fileUri`);
    }

    const parsed = JSON.parse(uploadText || "{}") as { file?: Json; name?: unknown; uri?: unknown; state?: unknown };
    let file = (parsed.file ?? parsed) as Json;
    const rawName = typeof file.name === "string" ? file.name : "";
    let uri = typeof file.uri === "string" ? file.uri : "";
    let state = typeof file.state === "string" ? file.state : "ACTIVE";
    if (!rawName || !uri)
        throw new ProviderError("malformed", "Gemini File API upload returned no file name or uri");
    const name = validateGeminiFileName(rawName);
    uploadedFiles.push(name);

    const now = options.now ?? Date.now;
    const sleep = options.sleep ?? defaultSleep;
    const deadline = now() + kGeminiPollTimeoutMs;
    const apiBase = options.config.baseUrl.replace(/\/+$/, "");
    while (state === "PROCESSING") {
        if (signal.aborted)
            throw signal.reason ?? new ProviderError("cancelled");
        if (now() >= deadline)
            throw new ProviderError("timeout", "Gemini File API media processing timed out");
        await sleep(kGeminiPollIntervalMs, signal);
        const pollUrl = `${apiBase}/${name}`;
        const polled = options.relay && options.target
            ? (await sendRelayRequest(options.relay, {
                target: options.target,
                method: "GET",
                url: pollUrl,
                headers: [["x-goog-api-key", kKeyPlaceholder]],
            }, signal)).text
            : await (await options.fetch(pollUrl, {
                method: "GET",
                headers: { "x-goog-api-key": kKeyPlaceholder },
                signal,
            })).text();
        const next = JSON.parse(polled || "{}") as { file?: Json };
        file = (next.file ?? next) as Json;
        state = typeof file.state === "string" ? file.state : "ACTIVE";
        if (typeof file.uri === "string" && file.uri)
            uri = file.uri;
    }
    if (state === "FAILED") {
        const errMsg = typeof (file.error as Json | undefined)?.message === "string"
            ? String((file.error as Json).message)
            : "Gemini failed to process the uploaded media file";
        throw new ProviderError("rejected", errMsg);
    }
    return { name, uri };
}

async function deleteGeminiFile(options: ClientOptions, fileName: string): Promise<void> {
    const safeName = validateGeminiFileName(fileName);
    const apiBase = options.config.baseUrl.replace(/\/+$/, "");
    const url = `${apiBase}/${safeName}`;
    const signal = AbortSignal.timeout(kGeminiDeleteTimeoutMs);
    if (options.relay && options.target) {
        await sendRelayRequest(options.relay, {
            target: options.target,
            method: "DELETE",
            url,
            headers: [["x-goog-api-key", kKeyPlaceholder]],
        }, signal);
    } else {
        await options.fetch(url, {
            method: "DELETE",
            headers: { "x-goog-api-key": kKeyPlaceholder },
            signal,
        });
    }
}

/** Gemini's history: a tool result goes back as a `functionResponse` named after its call, ids kept. */
async function buildContents(
    options: ClientOptions,
    request: Request,
    search: boolean,
    signal: AbortSignal,
    uploadedFiles: string[],
): Promise<Json[]> {
    const inlineLimit = options.inlineMediaLimitBytes ?? kGeminiInlineMaxBytes;
    let inlineBytes = 0;
    const callNames = new Map<string, string>();
    const out: Json[] = [];
    for (const message of request.messages) {
        const kept = search && message.author === "assistant"
            ? providerState(message, "gemini") as Json[] | undefined : undefined;
        if (kept) {
            for (const part of kept) {
                const call = part.functionCall as Json | undefined;
                if (call?.id && typeof call.name === "string")
                    callNames.set(String(call.id), call.name);
            }
            out.push({ role: "model", parts: kept });
            continue;
        }
        const parts: Json[] = [];
        for (const p of message.parts)
            if (p.type === "toolResult")
                parts.push({
                    functionResponse: {
                        ...(p.callId ? { id: p.callId } : {}),
                        name: callNames.get(p.callId) ?? "",
                        response: { [p.isError ? "error" : "result"]: p.content },
                    },
                });
        for (const p of message.parts) {
            if (p.type === "text" && p.text) {
                parts.push({ text: p.text });
            } else if (p.type === "image") {
                inlineBytes += p.base64.length;
                parts.push({ inlineData: { mimeType: p.mediaType, data: p.base64 } });
            } else if (p.type === "audio" || p.type === "video") {
                let mediaPart: Json;
                if (p.fileUri) {
                    mediaPart = { fileData: { mimeType: p.mimeType, fileUri: p.fileUri } };
                } else if (!p.fileHandle && p.data && inlineBytes + p.data.length < inlineLimit) {
                    inlineBytes += p.data.length;
                    mediaPart = { inlineData: { mimeType: p.mimeType, data: p.data } };
                } else {
                    const uploaded = await uploadGeminiMedia(options, p, signal, uploadedFiles);
                    mediaPart = { fileData: { mimeType: p.mimeType, fileUri: uploaded.uri } };
                }
                if (p.type === "video") {
                    const videoMetadata = videoMetadataOf(p);
                    if (videoMetadata)
                        mediaPart.videoMetadata = videoMetadata;
                    if (p.mediaResolution)
                        mediaPart.mediaResolution = { level: kMediaResolutionLevels[p.mediaResolution] };
                }
                parts.push(mediaPart);
            } else if (p.type === "toolCall") {
                callNames.set(p.id, p.name);
                parts.push({
                    functionCall: { ...(p.id ? { id: p.id } : {}), name: p.name, args: argumentsObject(p.argumentsJson) },
                    ...(p.signature ? { thoughtSignature: p.signature } : {}),
                });
            }
        }
        if (parts.length)
            out.push({ role: message.author === "user" ? "user" : "model", parts });
    }
    return out;
}

/** The SDK builds `<baseUrl>/<apiVersion>/...`, so the base's last path segment is the API version. */
function httpBase(baseUrl: string): { baseUrl: string; apiVersion: string } {
    const url = new URL(baseUrl);
    const segments = url.pathname.replace(/\/+$/, "").split("/");
    const apiVersion = segments.pop() ?? "";
    url.pathname = segments.join("/") || "/";
    return { baseUrl: url.toString().replace(/\/+$/, ""), apiVersion };
}

function statusOf(error: unknown): number | undefined {
    const e = error as { name?: unknown; status?: unknown };
    return e?.name === "ApiError" && typeof e.status === "number" ? e.status : undefined;
}

/** Calls `seen` with each `data:` event's JSON as the body streams through. */
function tapped(fetchFn: typeof fetch, seen: (event: Json) => void): typeof fetch {
    const wrapped = async (...args: Parameters<typeof fetch>) => {
        const response = await fetchFn(...args);
        if (!response.body)
            return response;
        const decoder = new TextDecoder();
        let pending = "";
        const body = response.body.pipeThrough(new TransformStream<Uint8Array, Uint8Array>({
            transform(chunk, controller) {
                pending += decoder.decode(chunk, { stream: true });
                const lines = pending.split(/\r\n|\r|\n/);
                pending = lines.pop() ?? "";
                for (const line of lines) {
                    if (!line.startsWith("data:"))
                        continue;
                    try {
                        seen(JSON.parse(line.slice(5)) as Json);
                    } catch {}
                }
                controller.enqueue(chunk);
            },
        }));
        return new Response(body, { status: response.status, statusText: response.statusText, headers: response.headers });
    };
    return wrapped as typeof fetch;
}

/**
 * The system prompt and context as `systemInstruction`, then the tools by name: Gemini's cacheable prefix. Google
 * Search beside functions needs the server tool invocations back and VALIDATED calling (Gemini 3 and later).
 */
function prefix(request: Request, search: boolean): Json {
    const texts = prefixTexts(request);
    const functions = sortedTools(request).map((t) => ({
        name: t.name, description: t.description, parametersJsonSchema: schemaObject(t.parametersJson),
    }));
    const tool: Json = {
        ...(functions.length ? { functionDeclarations: functions } : {}),
        ...(search ? { googleSearch: {}, urlContext: {} } : {}),
    };
    return {
        ...(texts.length ? { systemInstruction: { parts: texts.map((text) => ({ text })) } } : {}),
        ...(Object.keys(tool).length ? { tools: [tool] } : {}),
        ...(search && functions.length
            ? { toolConfig: { includeServerSideToolInvocations: true, functionCallingConfig: { mode: "VALIDATED" } } }
            : {}),
    };
}

function addGrounding(out: Collector, metadata: Json | undefined): void {
    if (!metadata)
        return;
    const chunks = ((metadata.groundingChunks as Json[] | undefined) ?? []).map((c) => (c.web ?? {}) as Json);
    for (const support of (metadata.groundingSupports as Json[] | undefined) ?? []) {
        const segment = (support.segment ?? {}) as Json;
        const quote = typeof segment.text === "string" ? segment.text : undefined;
        // Google leaves out a zero startIndex.
        const placement: Placement | undefined = quote !== undefined && typeof segment.endIndex === "number"
            ? { unit: "utf8", base: 0, start: Number(segment.startIndex ?? 0), end: segment.endIndex, text: quote }
            : undefined;
        for (const i of (support.groundingChunkIndices as number[] | undefined) ?? [])
            if (chunks[i])
                out.addCitation(String(chunks[i].uri ?? ""), String(chunks[i].title ?? ""), quote, placement);
    }
    for (const chunk of chunks)
        out.addCitation(String(chunk.uri ?? ""), String(chunk.title ?? ""));
    for (const query of (metadata.webSearchQueries as unknown[] | undefined) ?? [])
        if (typeof query === "string")
            out.addSearch({ kind: "search", query });
    out.addFound(chunks.map((c) => String(c.uri ?? "")));
    const suggestions = (metadata.searchEntryPoint as Json | undefined)?.renderedContent;
    out.setSearchSuggestions(typeof suggestions === "string" ? suggestions : undefined);
}

function failure(error: unknown): unknown {
    const status = statusOf(error);
    return status === undefined ? error : new ProviderError(kindOfStatus(status), messageInside((error as Error).message), status);
}

export function geminiClient(options: ClientOptions): Client {
    const { config, fetch } = options;
    let finishMessage = "";
    // @google/genai drops a candidate's finishMessage, so it is read from the raw stream.
    const raw = tapped(fetch, (event) => {
        const message = ((event.candidates as Json[] | undefined)?.[0])?.finishMessage;
        if (typeof message === "string")
            finishMessage = message;
    });
    const ai = new (sdk("gemini").GoogleGenAI)({
        apiKey: kKeyPlaceholder,
        vertexai: false,
        httpOptions: { ...httpBase(config.baseUrl), fetch: raw },
    });
    return {
        async models(signal) {
            const pager = await ai.models.list({ config: { pageSize: 1000, abortSignal: signal } });
            return geminiModels(pager.page as unknown[]);
        },
        async createCache(request, ttlSeconds, signal) {
            try {
                const cache = await ai.caches.create({
                    model: request.model,
                    config: { abortSignal: signal, ttl: `${ttlSeconds}s`, ...prefix(request, nativeSearch(config, request)) } as never,
                });
                if (!cache.name)
                    throw new ProviderError("malformed", "the provider made a cache without a name");
                return cache.name;
            } catch (error) {
                throw failure(error);
            }
        },
        async deleteCache(name, signal) {
            try {
                await ai.caches.delete({ name, config: { abortSignal: signal } });
            } catch (error) {
                throw failure(error);
            }
        },
        async complete(request, out, signal, cache) {
            const search = nativeSearch(config, request);
            const thinking = thinkingConfig(request.model, request.reasoningEffort);
            const rawParts: Json[] = [];
            const uploadedFiles: string[] = [];
            let serverTools = false;
            let stop: StopReason | undefined;
            try {
                const contents = await buildContents(options, request, search, signal, uploadedFiles);
                const stream = await ai.models.generateContentStream({
                    model: request.model,
                    contents: contents as never,
                    config: {
                        abortSignal: signal,
                        ...(cache ? { cachedContent: cache } : prefix(request, search) as never),
                        ...(request.maxOutputTokens !== undefined ? { maxOutputTokens: request.maxOutputTokens } : {}),
                        ...(thinking ? { thinkingConfig: thinking as never } : {}),
                    },
                });
                for await (const chunk of stream as AsyncIterable<Json>) {
                    const u = chunk.usageMetadata as Json | undefined;
                    if (u && Object.keys(u).length) {
                        out.usage = usage(
                            Number(u.promptTokenCount ?? 0) + Number(u.toolUsePromptTokenCount ?? 0),
                            Number(u.candidatesTokenCount ?? 0) + Number(u.thoughtsTokenCount ?? 0),
                            { cachedInputTokens: Number(u.cachedContentTokenCount ?? 0) });
                    }
                    if ((chunk.promptFeedback as Json | undefined)?.blockReason)
                        return "refused";
                    const candidate = ((chunk.candidates as Json[] | undefined) ?? [])[0] ?? {};
                    addGrounding(out, candidate.groundingMetadata as Json | undefined);
                    for (const part of (((candidate.content as Json | undefined)?.parts as Json[] | undefined) ?? [])) {
                        rawParts.push(part);
                        if (part.toolCall || part.toolResponse)
                            serverTools = true;
                        if (part.thought)
                            continue;
                        const call = part.functionCall as Json | undefined;
                        if (call) {
                            const index = out.callCount;
                            out.startCall(index, String(call.id || `call_${index}`), String(call.name ?? ""));
                            out.addArguments(index, JSON.stringify(call.args ?? {}));
                            out.setSignature(index, typeof part.thoughtSignature === "string" ? part.thoughtSignature : undefined);
                        } else {
                            out.addText(typeof part.text === "string" ? part.text : undefined);
                        }
                    }
                    const reason = typeof candidate.finishReason === "string" ? candidate.finishReason : "";
                    if (!reason)
                        continue;
                    const detail = finishMessage || reason;
                    if (reason === "MAX_TOKENS" || reason === "CONTINUATION")
                        stop = "maxTokens";
                    else if (kRefused.has(reason))
                        stop = "refused";
                    else if (kMalformed.has(reason))
                        throw new ProviderError("malformed", detail);
                    else if (reason === "MISSING_THOUGHT_SIGNATURE")
                        throw new ProviderError("rejected", detail);
                    else if (reason === "PUP_LIMITED_DISABLED")
                        throw new ProviderError("unauthorized", detail);
                    else
                        stop = out.callCount > 0 ? "toolUse" : "end";
                }
            } catch (error) {
                throw failure(error);
            } finally {
                for (const fileName of uploadedFiles)
                    await deleteGeminiFile(options, fileName).catch(() => {});
            }
            if (!stop)
                throw new ProviderError("malformed", "the stream ended before the response finished");
            if (serverTools)
                out.keepProviderState("gemini", rawParts);
            return stop;
        },
    };
}
