import type { ImageBudget } from "../tools/images";
import { pngFromBgra } from "../tools/png";
import type { HikariCalls } from "../tools/toolset";
import type { AudioPart, Capabilities, FallbackFrame, Message, Part, VideoPart } from "./types";

export const kDefaultFilmstripFrames = 6;
export const kMaxFilmstripFrames = 8;
const kPeakBuckets = 32;

export function parseOffsetMs(value: string | number | undefined): number | undefined {
    if (value === undefined)
        return undefined;
    if (typeof value === "number")
        return Number.isFinite(value) && value >= 0 ? Math.round(value * 1000) : undefined;
    const trimmed = value.trim();
    const numeric = trimmed.endsWith("s") ? Number(trimmed.slice(0, -1)) : Number(trimmed);
    return Number.isFinite(numeric) && numeric >= 0 ? Math.round(numeric * 1000) : undefined;
}

export function formatTimestampMs(ms: number): string {
    const clamped = Math.max(0, Math.round(ms));
    const minutes = Math.floor(clamped / 60_000);
    const seconds = ((clamped % 60_000) / 1000).toFixed(3).padStart(6, "0");
    return `${String(minutes).padStart(2, "0")}:${seconds}`;
}

export function formatDurationSeconds(ms: number | undefined): string {
    if (ms === undefined || !Number.isFinite(ms) || ms < 0)
        return "unknown duration";
    return `${(ms / 1000).toFixed(2)}s`;
}

export function summarizeAudioPeaks(
    startMs: number,
    endMs: number,
    min: readonly number[],
    max: readonly number[],
): string {
    const count = Math.min(min.length, max.length);
    const duration = formatDurationSeconds(Math.max(0, endMs - startMs));
    if (count === 0)
        return `audio_peaks (${formatTimestampMs(startMs)}..${formatTimestampMs(endMs)}, ${duration}): no samples`;
    let peak = 0;
    let sumAbs = 0;
    let activeBuckets = 0;
    const bucketMs = (endMs - startMs) / count;
    const activeSpans: string[] = [];
    let spanStart: number | undefined;

    for (let i = 0; i < count; ++i) {
        const amp = Math.max(Math.abs(min[i]!), Math.abs(max[i]!));
        if (amp > peak)
            peak = amp;
        sumAbs += amp;
        const active = amp >= 0.05;
        if (active) {
            ++activeBuckets;
            if (spanStart === undefined)
                spanStart = startMs + i * bucketMs;
        } else if (spanStart !== undefined) {
            activeSpans.push(`${formatTimestampMs(spanStart)}-${formatTimestampMs(startMs + i * bucketMs)}`);
            spanStart = undefined;
        }
    }
    if (spanStart !== undefined)
        activeSpans.push(`${formatTimestampMs(spanStart)}-${formatTimestampMs(endMs)}`);

    const avg = sumAbs / count;
    const activePct = Math.round((activeBuckets / count) * 100);
    const spansText = activeSpans.length > 0 ? activeSpans.slice(0, 6).join(", ") : "mostly silent";
    return `audio_peaks (${formatTimestampMs(startMs)}..${formatTimestampMs(endMs)}, duration ${duration}): ` +
        `peak=${peak.toFixed(2)}, avg=${avg.toFixed(2)}, active=${activePct}% (${spansText})`;
}

function filmstripTimestamps(startMs: number, endMs: number, count: number): number[] {
    const clampedCount = Math.max(1, Math.min(count, kMaxFilmstripFrames));
    if (endMs <= startMs || clampedCount === 1)
        return [startMs];
    const span = endMs - startMs;
    const out: number[] = [];
    for (let i = 0; i < clampedCount; ++i) {
        const t = Math.round(startMs + (span * i) / (clampedCount - 1));
        if (out.length === 0 || t > out.at(-1)!)
            out.push(t);
    }
    return out;
}

export interface FallbackOptions {
    imageBudget: ImageBudget;
    maxFrames?: number;
    signal?: AbortSignal;
}

/**
 * Converts a `VideoPart` into a bounded timestamped PNG filmstrip + `audio_peaks` summary
 * for models without native raw video support (e.g. Anthropic Claude).
 */
export async function buildVideoFilmstripFallback(
    part: VideoPart,
    api: HikariCalls,
    options: FallbackOptions,
): Promise<Part[]> {
    const startMs = parseOffsetMs(part.startOffset) ?? 0;
    const explicitEndMs = parseOffsetMs(part.endOffset);
    const durationMs = part.durationMs ?? (explicitEndMs !== undefined ? Math.max(0, explicitEndMs - startMs) : undefined);
    const endMs = explicitEndMs ?? (durationMs !== undefined ? startMs + durationMs : startMs + 5_000);
    const frameLimit = Math.min(options.maxFrames ?? kDefaultFilmstripFrames, kMaxFilmstripFrames);

    const frames: FallbackFrame[] = [...(part.fallbackFrames ?? [])].slice(0, frameLimit);
    if (frames.length === 0) {
        const timestamps = filmstripTimestamps(startMs, endMs, frameLimit);
        const maxEdge = Math.min(768, options.imageBudget.maxEdge);
        for (const ts of timestamps) {
            if (options.signal?.aborted)
                break;
            try {
                const { frame } = await api.call("video.frame_at_time", { time: ts }, options.signal);
                const rendered = await api.call("video.frame", {
                    frame,
                    subtitles: part.burned ?? true,
                    ...(part.document !== undefined ? { document: part.document } : {}),
                    ...(part.line !== undefined ? { line: part.line } : {}),
                    maxEdge,
                    maxPixels: options.imageBudget.maxPixels,
                }, options.signal);
                const png = pngFromBgra(rendered.width, rendered.height, Buffer.from(rendered.data, "base64"));
                frames.push({
                    timestampMs: ts,
                    mediaType: "image/png",
                    base64: Buffer.from(png).toString("base64"),
                });
            } catch {
                break;
            }
        }
    }

    let peaksSummary = part.audioPeaksSummary;
    if (!peaksSummary && endMs > startMs && !options.signal?.aborted) {
        try {
            const peaks = await api.call("audio.peaks", {
                start: startMs,
                end: endMs,
                buckets: kPeakBuckets,
            }, options.signal);
            peaksSummary = summarizeAudioPeaks(peaks.start, peaks.end, peaks.min, peaks.max);
        } catch {
            peaksSummary = `audio_peaks: unavailable (duration ${formatDurationSeconds(durationMs ?? (endMs - startMs))})`;
        }
    }

    const out: Part[] = [
        {
            type: "text",
            text: `[Native video unsupported on this model — ${frames.length}-frame filmstrip fallback for ` +
                `${part.mimeType} (${formatTimestampMs(startMs)}..${formatTimestampMs(endMs)}, ` +
                `duration ${formatDurationSeconds(durationMs ?? (endMs - startMs))})]`,
        },
    ];
    for (let i = 0; i < frames.length; ++i) {
        const f = frames[i]!;
        out.push({ type: "text", text: `[Frame ${i + 1}/${frames.length} @ ${formatTimestampMs(f.timestampMs)}]` });
        out.push({ type: "image", mediaType: f.mediaType, base64: f.base64 });
    }
    if (peaksSummary)
        out.push({ type: "text", text: peaksSummary });
    return out;
}

/** Converts an `AudioPart` into an `audio_peaks` + duration summary when native audio is unsupported. */
export async function buildAudioFallback(
    part: AudioPart,
    api: HikariCalls,
    signal?: AbortSignal,
): Promise<Part[]> {
    let summary = part.audioPeaksSummary;
    const durationMs = part.durationMs;
    if (!summary && durationMs !== undefined && durationMs > 0) {
        try {
            const peaks = await api.call("audio.peaks", { start: 0, end: durationMs, buckets: kPeakBuckets }, signal);
            summary = summarizeAudioPeaks(peaks.start, peaks.end, peaks.min, peaks.max);
        } catch {}
    }
    const header = `[Native audio unsupported on this model — ${part.mimeType}, duration ${formatDurationSeconds(durationMs)}]`;
    return [{ type: "text", text: summary ? `${header}\n${summary}` : header }];
}

/**
 * Rewrites `video` and `audio` parts into filmstrip/peaks fallbacks when the target model
 * lacks native support, leaving supported modalities untouched.
 */
export async function adaptMessagesForCapabilities(
    messages: readonly Message[],
    capabilities: Capabilities,
    api: HikariCalls,
    options: FallbackOptions,
): Promise<Message[]> {
    const needsVideoFallback = !capabilities.video;
    const needsAudioFallback = !(capabilities.audio ?? capabilities.video);
    if (!needsVideoFallback && !needsAudioFallback)
        return [...messages];

    const adapted: Message[] = [];
    for (const message of messages) {
        if (message.author !== "user" || !message.parts.some((p) =>
            (needsVideoFallback && p.type === "video") || (needsAudioFallback && p.type === "audio"))) {
            adapted.push(message);
            continue;
        }
        const nextParts: Part[] = [];
        for (const part of message.parts) {
            if (part.type === "video" && needsVideoFallback)
                nextParts.push(...await buildVideoFilmstripFallback(part, api, options));
            else if (part.type === "audio" && needsAudioFallback)
                nextParts.push(...await buildAudioFallback(part, api, options.signal));
            else
                nextParts.push(part);
        }
        adapted.push({ ...message, parts: nextParts });
    }
    return adapted;
}
