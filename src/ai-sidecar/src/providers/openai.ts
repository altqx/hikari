import type OpenAI from "openai";

import { uploadMultipartFileHandle } from "../http";
import { cacheControl, markLast, marksCache, prefixTexts, sortedTools, usage } from "./cache";
import { catalogueModels, isAstraVideoModel } from "./catalogue";
import { type Client, type ClientOptions, messageInside } from "./client";
import { type Collector, type Placement, schemaObject } from "./collector";
import { ProviderError, streamError, wrapsProviderError } from "./errors";
import { kKeyPlaceholder } from "./relay";
import { sdk as loadSdk } from "./sdks";
import { nativeSearch } from "./search";
import type { AudioPart, Message, Part, ProviderConfig, Request, StopReason, VideoPart, VideoReadCall } from "./types";

type Json = Record<string, unknown>;

const dataUrl = (part: Extract<Part, { type: "image" }>) => `data:${part.mediaType};base64,${part.base64}`;

function audioFormatOf(mimeType: string): string {
    const lower = mimeType.toLowerCase().split(";")[0]!.trim();
    if (lower === "audio/mpeg" || lower === "audio/mp3")
        return "mp3";
    if (lower === "audio/wav" || lower === "audio/x-wav" || lower === "audio/wave")
        return "wav";
    if (lower === "audio/ogg" || lower === "audio/opus")
        return "ogg";
    if (lower === "audio/flac")
        return "flac";
    if (lower === "audio/mp4" || lower === "audio/m4a")
        return "m4a";
    if (lower === "audio/webm")
        return "webm";
    return "wav";
}

function fileExtensionOf(mimeType: string, fallback: string): string {
    const lower = mimeType.toLowerCase().split(";")[0]!.trim();
    if (lower === "video/mp4")
        return "mp4";
    if (lower === "video/webm")
        return "webm";
    if (lower === "audio/wav" || lower === "audio/x-wav")
        return "wav";
    if (lower === "audio/mpeg" || lower === "audio/mp3")
        return "mp3";
    if (lower === "audio/ogg" || lower === "audio/opus")
        return "ogg";
    if (lower === "audio/mp4" || lower === "audio/m4a")
        return "m4a";
    return fallback;
}

function formatDurationLabel(ms: number | undefined): string {
    if (ms === undefined || !Number.isFinite(ms))
        return "unknown duration";
    return `${(ms / 1000).toFixed(2)}s`;
}

function formatTimestamp(ms: number): string {
    const clamped = Math.max(0, Math.round(ms));
    const minutes = Math.floor(clamped / 60_000);
    const seconds = ((clamped % 60_000) / 1000).toFixed(3).padStart(6, "0");
    return `${String(minutes).padStart(2, "0")}:${seconds}`;
}

function fallbackBlocksForVideo(part: VideoPart, imageBlock: (mediaType: string, base64: string) => Json,
    textBlock: (text: string) => Json): Json[] {
    const blocks: Json[] = [];
    const header = `[Video attachment (${part.mimeType}, ${formatDurationLabel(part.durationMs)}) — represented as filmstrip frames]`;
    blocks.push(textBlock(header));
    if (part.fallbackFrames?.length) {
        for (let i = 0; i < part.fallbackFrames.length; ++i) {
            const frame = part.fallbackFrames[i]!;
            blocks.push(textBlock(`[Frame ${i + 1}/${part.fallbackFrames.length} @ ${formatTimestamp(frame.timestampMs)}]`));
            blocks.push(imageBlock(frame.mediaType, frame.base64));
        }
    }
    if (part.audioPeaksSummary)
        blocks.push(textBlock(part.audioPeaksSummary));
    return blocks;
}

function sdk({ config, fetch }: ClientOptions): OpenAI {
    const openRouter = config.preset === "openrouter";
    return new (loadSdk("openai").default)({
        apiKey: kKeyPlaceholder,
        baseURL: config.baseUrl,
        fetch,
        maxRetries: 0,
        organization: null,
        project: null,
        defaultHeaders: openRouter ? { "HTTP-Referer": "https://hikarisub.org", "X-Title": "HikariSub" } : {},
    });
}

async function models(client: OpenAI, signal: AbortSignal) {
    const body = await client.get<{ data?: unknown }>("/models", { signal });
    return catalogueModels(Array.isArray(body?.data) ? body.data : []);
}

/** OpenRouter caches these vendors' models only where the request marks the prefix. */
function takesCacheMarks(config: ProviderConfig, model: string): boolean {
    return config.preset === "openrouter" && (model.startsWith("anthropic/") || model.startsWith("google/"));
}

const detail = (value: unknown, key: string) => Number((value as Json | undefined)?.[key] ?? 0);

/** OpenAI-style `start_index` and `end_index` count characters, as code points, from `base`. */
function placement(c: Json, base: number): Placement | undefined {
    return typeof c.start_index === "number" && typeof c.end_index === "number"
        ? { unit: "codePoints", base, start: c.start_index, end: c.end_index }
        : undefined;
}

function addAnnotations(out: Collector, annotations: unknown): void {
    for (const a of (Array.isArray(annotations) ? annotations : []) as Json[]) {
        const c = (a.type === "url_citation" ? a.url_citation : undefined) as Json | undefined;
        if (c)
            out.addCitation(String(c.url ?? ""), String(c.title ?? ""), typeof c.content === "string" ? c.content : undefined,
                placement(c, 0));
    }
}

function chatMessages(request: Request, markCache: boolean): Json[] {
    const out: Json[] = [];
    const prefix: Json[] = prefixTexts(request).map((text) => ({ type: "text", text }));
    if (markCache)
        markLast(prefix, cacheControl(request.cacheLifetime));
    for (const block of prefix)
        out.push({ role: "system", content: block.cache_control ? [block] : block.text });
    for (const message of request.messages) {
        if (message.author === "assistant") {
            const text = message.parts.flatMap((p) => (p.type === "text" ? [p.text] : [])).join("");
            const calls = message.parts.flatMap((p) => (p.type === "toolCall"
                ? [{ id: p.id, type: "function", function: { name: p.name, arguments: p.argumentsJson } }]
                : []));
            out.push({ role: "assistant", content: text || null, ...(calls.length ? { tool_calls: calls } : {}) });
            continue;
        }
        for (const p of message.parts)
            if (p.type === "toolResult")
                out.push({ role: "tool", tool_call_id: p.callId, content: p.content });
        const content = message.parts.flatMap((p): Json[] => {
            if (p.type === "text")
                return [{ type: "text", text: p.text }];
            if (p.type === "image")
                return [{ type: "image_url", image_url: { url: dataUrl(p) } }];
            if (p.type === "audio") {
                if (p.data)
                    return [{ type: "input_audio", input_audio: { data: p.data, format: audioFormatOf(p.mimeType) } }];
                const summary = p.audioPeaksSummary
                    ?? `[Audio attachment (${p.mimeType}, ${formatDurationLabel(p.durationMs)}) — inline data unavailable]`;
                return [{ type: "text", text: summary }];
            }
            if (p.type === "video") {
                if (p.data)
                    return [{ type: "video_url", video_url: { url: `data:${p.mimeType};base64,${p.data}` } }];
                return fallbackBlocksForVideo(
                    p,
                    (mediaType, base64) => ({ type: "image_url", image_url: { url: `data:${mediaType};base64,${base64}` } }),
                    (text) => ({ type: "text", text }),
                );
            }
            return [];
        });
        if (content.length)
            out.push({ role: "user", content });
    }
    if (markCache) {
        const lastUser = out.findLast((m) => m.role === "user");
        if (lastUser)
            markLast(lastUser.content as Json[], cacheControl(request.cacheLifetime));
    }
    return out;
}

/** OpenAI's own Chat Completions refuses an effort beside tools; Responses takes both. */
function chatEffort(config: ProviderConfig, request: Request): Json {
    if (!request.reasoningEffort)
        return {};
    if (config.preset === "openrouter")
        return { reasoning: { effort: request.reasoningEffort } };
    return config.preset === "openai" && request.tools?.length ? {} : { reasoning_effort: request.reasoningEffort };
}

const kChatStops: Record<string, StopReason> = {
    stop: "end", tool_calls: "toolUse", function_call: "toolUse", length: "maxTokens", content_filter: "refused",
};

function chatClient(options: ClientOptions): Client {
    const client = sdk(options);
    return {
        models: (signal) => models(client, signal),
        async complete(request, out, signal) {
            const body: Json = {
                model: request.model,
                messages: chatMessages(request, marksCache(request) && takesCacheMarks(options.config, request.model)),
                stream: true,
                stream_options: { include_usage: true },
                ...chatEffort(options.config, request),
            };
            if (options.config.preset === "openrouter") {
                body.usage = { include: true };
                if (request.cacheKey)
                    body.prompt_cache_key = request.cacheKey;
            }
            if (request.maxOutputTokens !== undefined)
                body.max_tokens = request.maxOutputTokens;
            const tools: Json[] = sortedTools(request).map((t) => ({
                type: "function",
                function: { name: t.name, description: t.description, parameters: schemaObject(t.parametersJson) },
            }));
            if (nativeSearch(options.config, request))
                tools.push({ type: "openrouter:web_search" }, { type: "openrouter:web_fetch" });
            if (tools.length)
                body.tools = tools;
            let stop: StopReason | undefined;
            try {
                const stream = await client.chat.completions.create(body as never, { signal });
                for await (const chunk of stream as unknown as AsyncIterable<Json>) {
                    const u = chunk.usage as Json | null | undefined;
                    if (u) {
                        out.usage = usage(Number(u.prompt_tokens ?? 0), Number(u.completion_tokens ?? 0), {
                            cachedInputTokens: detail(u.prompt_tokens_details, "cached_tokens"),
                            cacheWriteTokens: detail(u.prompt_tokens_details, "cache_write_tokens"),
                        });
                        if (typeof u.cost === "number")
                            out.usage.reportedCost = u.cost;
                    }
                    const choice = ((chunk.choices as Json[] | undefined) ?? [])[0];
                    if (!choice)
                        continue;
                    const delta = (choice.delta ?? {}) as Json;
                    out.addText(typeof delta.content === "string" ? delta.content : undefined);
                    addAnnotations(out, delta.annotations);
                    addAnnotations(out, (choice.message as Json | undefined)?.annotations);
                    for (const call of (delta.tool_calls as Json[] | undefined) ?? []) {
                        const index = Number(call.index ?? 0);
                        const fn = (call.function ?? {}) as Json;
                        if ("id" in call || "name" in fn)
                            out.startCall(index, String(call.id ?? ""), String(fn.name ?? ""));
                        out.addArguments(index, typeof fn.arguments === "string" ? fn.arguments : undefined);
                    }
                    const reason = typeof choice.finish_reason === "string" ? kChatStops[choice.finish_reason] : undefined;
                    if (reason)
                        stop = reason;
                }
            } catch (error) {
                if (error instanceof loadSdk("openai").APIError && error.status === undefined && !wrapsProviderError(error))
                    throw streamError(error.error);
                throw error;
            }
            if (!stop)
                throw new ProviderError("malformed", "the stream ended before the response finished");
            return stop;
        },
    };
}

async function uploadOpenAiFile(
    options: ClientOptions,
    part: AudioPart | VideoPart,
    signal: AbortSignal,
): Promise<string> {
    if (!options.relay || !options.target)
        throw new ProviderError("rejected", "fileHandle upload requires an active relay target");
    if (!part.fileHandle)
        throw new ProviderError("rejected", "fileHandle is required for streamed file upload");
    const cacheKey = `${options.config.id}\0openai\0${part.fileHandle}`;
    const cached = options.uploadedFiles?.get(cacheKey);
    if (cached)
        return cached;
    const ext = fileExtensionOf(part.mimeType, part.type === "audio" ? "wav" : "mp4");
    const base = options.config.baseUrl.replace(/\/+$/, "");
    const res = await uploadMultipartFileHandle(options.relay, {
        target: options.target,
        url: `${base}/files`,
        headers: [["authorization", `Bearer ${kKeyPlaceholder}`]],
        fields: { purpose: "user_data" },
        fileFieldName: "file",
        fileName: `${part.fileHandle}.${ext}`,
        mimeType: part.mimeType,
        fileHandle: part.fileHandle,
    }, signal);
    const parsed = JSON.parse(res.text || "{}") as { id?: unknown };
    if (typeof parsed.id !== "string" || !parsed.id)
        throw new ProviderError("malformed", "OpenAI Files API returned no file id");
    options.uploadedFiles?.set(cacheKey, parsed.id);
    return parsed.id;
}

function parseVideoReadCall(item: Json, fallbackExecution: "client" | "server"): VideoReadCall | undefined {
    const callId = typeof item.call_id === "string" ? item.call_id : "";
    if (!callId)
        return undefined;
    const execution = item.execution === "server" ? "server" : item.execution === "client" ? "client" : fallbackExecution;
    const rawModalities = Array.isArray(item.modalities)
        ? item.modalities.filter((m): m is "frames" | "audio" => m === "frames" || m === "audio")
        : [];
    const modalities: ("frames" | "audio")[] = rawModalities.length > 0 ? rawModalities : ["frames"];
    const framesObj = typeof item.frames === "object" && item.frames !== null ? item.frames as Json : undefined;
    const cropObj = typeof framesObj?.crop === "object" && framesObj.crop !== null ? framesObj.crop as Json : undefined;
    const sizeObj = typeof framesObj?.size === "object" && framesObj.size !== null ? framesObj.size as Json : undefined;
    const frames = framesObj
        ? {
            fps: typeof framesObj.fps === "number" && framesObj.fps > 0 ? framesObj.fps : 1,
            ...(cropObj && typeof cropObj.x === "number" && typeof cropObj.y === "number"
                && typeof cropObj.width === "number" && typeof cropObj.height === "number"
                ? { crop: { x: cropObj.x, y: cropObj.y, width: cropObj.width, height: cropObj.height } }
                : {}),
            ...(sizeObj && typeof sizeObj.width === "number" && typeof sizeObj.height === "number"
                ? { size: { width: sizeObj.width, height: sizeObj.height } }
                : {}),
        }
        : undefined;
    return {
        type: "videoReadCall",
        id: typeof item.id === "string" && item.id ? item.id : callId,
        callId,
        execution,
        ...(typeof item.video_id === "string" ? { videoId: item.video_id } : {}),
        ...(typeof item.file_id === "string" ? { fileId: item.file_id } : {}),
        startSeconds: typeof item.start_seconds === "number" ? item.start_seconds : 0,
        endSeconds: typeof item.end_seconds === "number" ? item.end_seconds : 0,
        modalities,
        ...(frames ? { frames } : {}),
    };
}

interface ResponsesBuildResult {
    input: Json[];
    videoReadExecution?: "client" | "server";
}

async function responsesInput(
    options: ClientOptions,
    request: Request,
    signal: AbortSignal,
): Promise<ResponsesBuildResult> {
    const astra = isAstraVideoModel(request.model);
    const openRouter = options.config.preset === "openrouter";
    const input: Json[] = [];
    let videoReadExecution: "client" | "server" | undefined;
    let videoSeq = 0;

    if (request.context)
        input.push({ role: "developer", content: [{ type: "input_text", text: request.context }] });

    for (const message of request.messages) {
        if (message.author === "assistant") {
            for (const p of message.parts) {
                if (p.type === "text") {
                    input.push({ role: "assistant", content: [{ type: "output_text", text: p.text }] });
                } else if (p.type === "toolCall") {
                    input.push({ type: "function_call", call_id: p.id, name: p.name, arguments: p.argumentsJson });
                } else if (p.type === "videoReadCall") {
                    input.push({
                        type: "video_read_call",
                        id: p.id,
                        call_id: p.callId,
                        execution: p.execution,
                        status: "completed",
                        start_seconds: p.startSeconds,
                        end_seconds: p.endSeconds,
                        modalities: p.modalities,
                        ...(p.videoId ? { video_id: p.videoId } : {}),
                        ...(p.fileId ? { file_id: p.fileId } : {}),
                        ...(p.frames ? { frames: p.frames } : {}),
                    });
                }
            }
            continue;
        }
        for (const p of message.parts) {
            if (p.type === "toolResult") {
                input.push({ type: "function_call_output", call_id: p.callId, output: p.content });
            } else if (p.type === "videoReadOutput") {
                const outputPayload: Json | string = p.error !== undefined
                    ? p.error
                    : {
                        ...(p.frames
                            ? {
                                frames: p.frames.map((f) => ({
                                    timestamp_seconds: f.timestampSeconds,
                                    image_url: f.imageUrl,
                                })),
                            }
                            : {}),
                        ...(p.audio
                            ? { audio: { start_seconds: p.audio.startSeconds, audio_url: p.audio.audioUrl } }
                            : {}),
                    };
                input.push({
                    type: "video_read_call_output",
                    call_id: p.callId,
                    execution: p.execution,
                    status: "completed",
                    output: outputPayload,
                });
            }
        }
        const content: Json[] = [];
        for (const p of message.parts) {
            if (p.type === "text") {
                content.push({ type: "input_text", text: p.text });
            } else if (p.type === "image") {
                content.push({ type: "input_image", image_url: dataUrl(p) });
            } else if (p.type === "audio") {
                if (p.fileId) {
                    content.push({ type: "input_audio", file_id: p.fileId });
                } else if (p.data) {
                    content.push({ type: "input_audio", audio_url: `data:${p.mimeType};base64,${p.data}` });
                } else if (p.fileHandle && options.relay && options.target) {
                    const fileId = await uploadOpenAiFile(options, p, signal);
                    content.push({ type: "input_audio", file_id: fileId });
                } else {
                    content.push({
                        type: "input_text",
                        text: p.audioPeaksSummary
                            ?? `[Audio attachment (${p.mimeType}, ${formatDurationLabel(p.durationMs)})]`,
                    });
                }
            } else if (p.type === "video") {
                if (astra) {
                    const wantsServer = p.execution === "server" || (Boolean(p.fileId) && p.execution !== "client" && !p.videoId);
                    const mode: "client" | "server" = videoReadExecution ?? (wantsServer ? "server" : "client");
                    videoReadExecution = mode;
                    if (mode === "client") {
                        const videoId = p.videoId ?? p.fileHandle ?? `video_${videoSeq++}`;
                        content.push({ type: "input_video_reference", execution: "client", video_id: videoId });
                    } else {
                        const fileId = p.fileId ?? await uploadOpenAiFile(options, p, signal);
                        content.push({ type: "input_video_reference", execution: "server", file_id: fileId });
                    }
                } else if (openRouter && p.data) {
                    content.push({ type: "input_video", video_url: `data:${p.mimeType};base64,${p.data}` });
                } else {
                    content.push(...fallbackBlocksForVideo(
                        p,
                        (mediaType, base64) => ({ type: "input_image", image_url: `data:${mediaType};base64,${base64}` }),
                        (text) => ({ type: "input_text", text }),
                    ));
                }
            }
        }
        if (content.length)
            input.push({ role: "user", content });
    }
    return { input, videoReadExecution };
}

function responsesError(error: Json, fallback = ""): ProviderError {
    const code = String(error.code ?? "");
    const limited = code.includes("rate_limit") || code.includes("usage_limit");
    return new ProviderError(limited ? "rateLimited" : "server", typeof error.message === "string" ? error.message : fallback);
}

function responsesClient(options: ClientOptions): Client {
    const client = sdk(options);
    return {
        models: (signal) => models(client, signal),
        async complete(request, out, signal) {
            const built = await responsesInput(options, request, signal);
            const body: Json = {
                model: request.model, input: built.input, stream: true, store: false,
            };
            if (request.system)
                body.instructions = request.system;
            if (request.reasoningEffort)
                body.reasoning = { effort: request.reasoningEffort };
            if (options.config.preset === "openai" && request.cacheKey)
                body.prompt_cache_key = request.cacheKey;
            if (request.maxOutputTokens !== undefined)
                body.max_output_tokens = request.maxOutputTokens;
            const tools: Json[] = sortedTools(request).map((t) => ({
                type: "function", name: t.name, description: t.description,
                parameters: schemaObject(t.parametersJson), strict: false,
            }));
            if (built.videoReadExecution)
                tools.push({ type: "video_read", execution: built.videoReadExecution });
            if (nativeSearch(options.config, request)) {
                tools.push({ type: "web_search" });
                body.include = ["web_search_call.action.sources"];
            }
            if (tools.length)
                body.tools = tools;
            let hasCalls = false;
            const textStarts = new Map<string, number>();
            const part = (event: Json) => `${String(event.item_id ?? "")}/${Number(event.content_index ?? 0)}`;
            try {
                const stream = await client.responses.create(body as never, { signal });
                for await (const event of stream as unknown as AsyncIterable<Json>) {
                    switch (event.type) {
                    case "response.output_text.delta":
                        if (!textStarts.has(part(event)))
                            textStarts.set(part(event), out.textLength);
                        out.addText(String(event.delta ?? ""));
                        break;
                    case "response.output_text.annotation.added": {
                        const a = (event.annotation ?? {}) as Json;
                        const base = textStarts.get(part(event));
                        if (a.type === "url_citation")
                            out.addCitation(String(a.url ?? ""), String(a.title ?? ""), undefined,
                                base === undefined ? undefined : placement(a, base));
                        break;
                    }
                    case "response.output_item.added": {
                        const item = (event.item ?? {}) as Json;
                        if (item.type === "function_call") {
                            hasCalls = true;
                            out.startCall(Number(event.output_index ?? 0), String(item.call_id ?? ""), String(item.name ?? ""));
                        }
                        break;
                    }
                    case "response.output_item.done": {
                        const item = (event.item ?? {}) as Json;
                        if (item.type === "video_read_call") {
                            if (built.videoReadExecution === "client") {
                                const call = parseVideoReadCall(item, "client");
                                if (call && call.execution === "client") {
                                    hasCalls = true;
                                    out.addVideoReadCall(call);
                                }
                            }
                            break;
                        }
                        const action = (item.action ?? {}) as Json;
                        if (item.type !== "web_search_call")
                            break;
                        if (action.type === "search") {
                            out.addSearch({ kind: "search", ...(typeof action.query === "string" ? { query: action.query } : {}) });
                            out.addFound(((action.sources as Json[] | undefined) ?? []).map((r) => String(r.url ?? "")));
                        } else if (action.type === "open_page" && typeof action.url === "string") {
                            out.addSearch({ kind: "read", url: action.url });
                        }
                        break;
                    }
                    case "response.function_call_arguments.delta":
                        out.addArguments(Number(event.output_index ?? 0), String(event.delta ?? ""));
                        break;
                    case "response.completed":
                    case "response.incomplete": {
                        const response = (event.response ?? {}) as Json;
                        const u = (response.usage ?? {}) as Json;
                        out.usage = usage(Number(u.input_tokens ?? 0), Number(u.output_tokens ?? 0), {
                            cachedInputTokens: detail(u.input_tokens_details, "cached_tokens"),
                            cacheWriteTokens: detail(u.input_tokens_details, "cache_write_tokens"),
                        });
                        const incomplete = (response.incomplete_details as Json | undefined)?.reason;
                        if (incomplete === "max_output_tokens")
                            return "maxTokens";
                        if (incomplete === "content_filter")
                            return "refused";
                        return hasCalls ? "toolUse" : "end";
                    }
                    case "response.failed":
                        throw responsesError(((event.response as Json | undefined)?.error ?? {}) as Json);
                    }
                }
            } catch (error) {
                if (error instanceof loadSdk("openai").APIError && error.status === undefined && !wrapsProviderError(error))
                    throw responsesError((error.error ?? {}) as Json, messageInside(error.message));
                throw error;
            }
            throw new ProviderError("malformed", "the stream ended before the response finished");
        },
    };
}

export function openAiClient(options: ClientOptions): Client {
    return options.config.wire === "responses" ? responsesClient(options) : chatClient(options);
}
