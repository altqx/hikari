export const kWires = ["chat-completions", "responses", "anthropic-messages", "gemini"] as const;
export type Wire = typeof kWires[number];

export const kPresets = ["openrouter", "openai", "anthropic", "gemini", "custom"] as const;
export type Preset = typeof kPresets[number];

/** A provider as Qt sends it in `_hikari/providers.set`: everything but the key. */
export interface ProviderConfig {
    id: string;
    preset: Preset;
    wire: Wire;
    /** Ends before the endpoint path, e.g. "https://api.openai.com/v1". */
    baseUrl: string;
}

export const kSearchServices = ["brave", "tavily", "exa", "firecrawl"] as const;
export type SearchService = typeof kSearchServices[number];

export interface ProvidersSetParams {
    providers: ProviderConfig[];
    /** The service that searches for providers without their own search; absent when web search is off or none is set. */
    searchService?: SearchService;
}

export type MediaResolution = "low" | "medium" | "high";

export const kReasoningEfforts = ["low", "medium", "high"] as const;
export type ReasoningEffort = typeof kReasoningEfforts[number];

export interface FallbackFrame {
    timestampMs: number;
    mediaType: string;
    base64: string;
}

export interface AudioPart {
    type: "audio";
    /** Base64-encoded audio bytes for inline transfer. */
    data?: string;
    /** Opaque ClipStore handle (clipId) streamed directly by Rust via bodyFileHandle. */
    fileHandle?: string;
    mimeType: string;
    durationMs?: number;
    /** Optional pre-uploaded Files API file_id (OpenAI) or fileUri (Gemini). */
    fileId?: string;
    fileUri?: string;
    /** Optional audio_peaks summary for non-audio model fallback. */
    audioPeaksSummary?: string;
}

export interface VideoPart {
    type: "video";
    /** Base64-encoded video bytes for inline transfer (< 20 MiB). */
    data?: string;
    /** Opaque ClipStore handle (clipId) streamed directly by Rust via bodyFileHandle. */
    fileHandle?: string;
    mimeType: string;
    /** Start offset in seconds or Gemini duration string (e.g. "12.5s"). */
    startOffset?: string | number;
    /** End offset in seconds or Gemini duration string. */
    endOffset?: string | number;
    fps?: number;
    mediaResolution?: MediaResolution;
    durationMs?: number;
    /** Client video_id for OpenAI gpt-6.3-astra execution: "client". */
    videoId?: string;
    /** Execution mode for OpenAI video_read ("client" default, "server" fallback). */
    execution?: "client" | "server";
    /** Optional pre-uploaded Files API file_id (OpenAI) or fileUri (Gemini). */
    fileId?: string;
    fileUri?: string;
    /** Whether subtitles should be composited when answering client video_read calls. */
    burned?: boolean;
    document?: number;
    line?: number;
    /** Optional pre-extracted filmstrip frames and peaks summary for non-video models. */
    fallbackFrames?: FallbackFrame[];
    audioPeaksSummary?: string;
}

export interface VideoReadFrameOptions {
    fps: number;
    crop?: { x: number; y: number; width: number; height: number };
    size?: { width: number; height: number };
}

export interface VideoReadCall {
    type: "videoReadCall";
    id: string;
    callId: string;
    execution: "client" | "server";
    videoId?: string;
    fileId?: string;
    startSeconds: number;
    endSeconds: number;
    modalities: ("frames" | "audio")[];
    frames?: VideoReadFrameOptions;
}

export interface VideoReadCallOutput {
    type: "videoReadOutput";
    callId: string;
    execution: "client" | "server";
    frames?: { timestampSeconds: number; imageUrl: string }[];
    audio?: { startSeconds: number; audioUrl: string };
    error?: string;
}

export type Part =
    | { type: "text"; text: string }
    | { type: "image"; mediaType: string; base64: string }
    | AudioPart
    | VideoPart
    | ToolCall
    | { type: "toolResult"; callId: string; content: string; isError?: boolean }
    | VideoReadCall
    | VideoReadCallOutput
    | ProviderState;

export type ContentPart = Part;

/**
 * An assistant message's content as the provider sent it, which goes back in its place on the same wire while the
 * request searches natively: the server tool parts Gemini needs back as they were, and Anthropic's search results
 * without its thinking.
 */
export interface ProviderState {
    type: "providerState";
    wire: Wire;
    /** A JSON array of the wire's own parts or content blocks. */
    json: string;
}

export interface ToolCall {
    type: "toolCall";
    id: string;
    name: string;
    argumentsJson: string;
    /** Opaque provider state that must go back with the call in the history (Gemini's thought signature). */
    signature?: string;
}

export interface Message {
    author: "user" | "assistant";
    parts: Part[];
}

export interface ToolDefinition {
    name: string;
    description: string;
    /** A JSON Schema object. */
    parametersJson: string;
}

export type CacheLifetime = "minutes" | "hour";

/**
 * Sent as system, tools sorted by name and then those search_tools found, context, then messages, so everything
 * before the messages is a prefix the provider can cache. Nothing that changes per turn belongs in system, tools or
 * context.
 */
export interface Request {
    model: string;
    system?: string;
    messages: Message[];
    tools?: ToolDefinition[];
    /** Pinned material that changes rarely, such as the document summary or the style list. */
    context?: string;
    /** The same for every turn of one conversation, so the provider routes its turns to one cache. */
    cacheKey?: string;
    cacheLifetime?: CacheLifetime;
    /**
     * Keeps system, tools and context in an explicit provider cache for the conversation (Gemini), for a large fixed
     * context reused over many turns. Needs cacheKey. Where no cache can be made, the request goes out whole.
     */
    explicitCache?: boolean;
    /**
     * False sends no cache markers, cache key or explicit cache. Providers that cache on their own (OpenAI, Gemini's
     * implicit cache) still may.
     */
    caching?: boolean;
    maxOutputTokens?: number;
    /** Offers the provider's own web search and page reading, where it has them. */
    webSearch?: boolean;
    /** How hard the model thinks; left out of the request where the model or its wire takes no such setting. */
    reasoningEffort?: ReasoningEffort;
}

export interface CompleteParams {
    /** Names this completion in its `session/update` notifications. */
    stream: number;
    providerId: string;
    request: Request;
}

/** Deletes the explicit cache kept for one conversation. */
export interface ConversationEndParams {
    providerId: string;
    cacheKey: string;
}

export interface ModelsListParams {
    providerId: string;
}

export interface Usage {
    inputTokens: number;
    outputTokens: number;
    /** Part of inputTokens: read from the provider's cache. */
    cachedInputTokens: number;
    /** Part of inputTokens: written to the provider's cache. */
    cacheWriteTokens: number;
    /** Part of cacheWriteTokens: kept for an hour. */
    cacheWriteHourTokens: number;
    /** What the provider says the request cost, when it says. */
    reportedCost?: number;
}

export type StopReason = "end" | "toolUse" | "maxTokens" | "refused";

/** A source an answer cites; `index` numbers the sources of one completion from 1, in the order first cited. */
export interface Citation {
    index: number;
    url: string;
    title: string;
    quote?: string;
    /**
     * Where the chip goes: [start, end) of `Finished.text` in UTF-16 code units. Only in `Finished`, and only when the
     * provider's offsets map onto the text; added in protocol 1 without a version change, so a reader ignores them.
     */
    start?: number;
    end?: number;
}

/** One search or page read the provider ran itself; `urls` are the pages a search found, when it says. */
export interface WebAction {
    kind: "search" | "read";
    query?: string;
    url?: string;
    urls?: string[];
}

export interface Finished {
    reason: StopReason;
    text: string;
    toolCalls: ToolCall[];
    videoReadCalls?: VideoReadCall[];
    usage: Usage;
    citations?: Citation[];
    /** Google's search suggestions as the HTML Gemini returned; its terms require showing them with the answer. */
    searchSuggestions?: string;
    /** The provider's own searches and page reads, in order. */
    searches?: WebAction[];
    /** Goes back in the assistant message's parts when the conversation continues. */
    providerState?: ProviderState;
}

export type Update =
    | { kind: "text"; text: string }
    | { kind: "toolCall"; index: number; id: string; name: string }
    | { kind: "toolArguments"; index: number; delta: string }
    | { kind: "usage"; usage: Usage }
    | { kind: "citation"; citation: Citation };

export interface UpdateParams {
    stream: number;
    update: Update;
}

export const kErrorKinds = [
    "noProvider", "noModel", "key", "insecureKey", "network", "timeout", "unauthorized", "rateLimited", "rejected",
    "server", "malformed", "cancelled",
] as const;
export type ErrorKind = typeof kErrorKinds[number];

/** The `data` of a provider failure's JSON-RPC error. */
export interface ErrorData {
    kind: ErrorKind;
    httpStatus: number;
    /** The provider's own message, shown to the user as is. */
    detail: string;
}

export interface Capabilities {
    tools: boolean;
    vision: boolean;
    video: boolean;
    audio?: boolean;
    reasoning?: boolean;
    fast?: boolean;
}

/** US dollars per million tokens. */
export interface Price {
    input: number;
    output: number;
    cachedInput?: number;
    cacheWrite?: number;
    cacheWriteHour?: number;
}

export interface Model {
    id: string;
    name: string;
    /** Absent when the catalogue doesn't say; the provider's defaults apply. */
    capabilities?: Capabilities;
    price?: Price;
    contextTokens?: number;
}

export interface ModelsListResult {
    models: Model[];
}
