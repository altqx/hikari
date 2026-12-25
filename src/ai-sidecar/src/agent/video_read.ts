import type { VideoPart, VideoReadCall, VideoReadCallOutput } from "../providers/types";
import type { ImageBudget } from "../tools/images";
import { pngFromBgra } from "../tools/png";
import type { HikariCalls } from "../tools/toolset";

const kMaxClientFramesPerCall = 16;
const kMaxClientAudioMs = 60_000;

export interface VideoReadContext {
    burned?: boolean;
    document?: number;
    line?: number;
}

export interface VideoReadFulfillOptions {
    imageBudget: ImageBudget;
    contexts?: ReadonlyMap<string, VideoReadContext>;
    signal?: AbortSignal;
    maxFrames?: number;
    maxAudioMs?: number;
}

export function sampleTimestamps(startSeconds: number, endSeconds: number, fps: number, maxFrames: number): number[] {
    const start = Number.isFinite(startSeconds) ? Math.max(0, startSeconds) : 0;
    const end = Number.isFinite(endSeconds) ? Math.max(start, endSeconds) : start;
    const rate = Number.isFinite(fps) && fps > 0 ? fps : 1;
    const limit = Math.max(1, Math.floor(maxFrames));
    if (end <= start)
        return [Number(start.toFixed(3))];
    const step = 1 / rate;
    const raw: number[] = [];
    for (let t = start; t < end - 1e-6 && raw.length < limit * 4; t += step) {
        const rounded = Number(t.toFixed(3));
        if (rounded < end)
            raw.push(rounded);
    }
    if (raw.length === 0)
        raw.push(Number(start.toFixed(3)));
    if (raw.length <= limit)
        return dedupeIncreasing(raw);
    const sampled: number[] = [];
    const span = end - start;
    for (let i = 0; i < limit; ++i) {
        const rounded = Number((start + (span * i) / limit).toFixed(3));
        if (rounded < end)
            sampled.push(rounded);
    }
    return sampled.length > 0 ? dedupeIncreasing(sampled) : [Number(start.toFixed(3))];
}

function dedupeIncreasing(times: number[]): number[] {
    const out: number[] = [];
    for (const t of times)
        if (out.length === 0 || t > out.at(-1)!)
            out.push(t);
    return out;
}

export function collectVideoContexts(messages: readonly { parts: readonly { type: string }[] }[]): Map<string, VideoReadContext> {
    const map = new Map<string, VideoReadContext>();
    let seq = 0;
    for (const message of messages) {
        for (const part of message.parts) {
            if (part.type !== "video")
                continue;
            const v = part as VideoPart;
            const id = v.videoId ?? v.fileHandle ?? `video_${seq++}`;
            map.set(id, {
                burned: v.burned ?? true,
                document: v.document,
                line: v.line,
            });
        }
    }
    return map;
}

/**
 * Fulfills an OpenAI `gpt-6.3-astra` client-executed `video_read` request locally via HA1
 * (`video.frame_at_time`, `video.frame`, `media.extract_audio`) with zero full-video upload.
 */
export async function fulfillVideoReadCall(
    call: VideoReadCall,
    api: HikariCalls,
    options: VideoReadFulfillOptions,
): Promise<VideoReadCallOutput> {
    const ctx = call.videoId ? options.contexts?.get(call.videoId) : undefined;
    const maxFrames = options.maxFrames ?? kMaxClientFramesPerCall;
    const maxAudioMs = options.maxAudioMs ?? kMaxClientAudioMs;
    const startSec = Number.isFinite(call.startSeconds) ? Math.max(0, call.startSeconds) : 0;
    const endSec = Number.isFinite(call.endSeconds) ? Math.max(startSec, call.endSeconds) : startSec;
    const wantsFrames = call.modalities.includes("frames");
    const wantsAudio = call.modalities.includes("audio");

    const framesOut: { timestampSeconds: number; imageUrl: string }[] = [];
    let audioOut: { startSeconds: number; audioUrl: string } | undefined;
    const errors: string[] = [];

    if (wantsFrames) {
        const fps = call.frames?.fps ?? 1;
        const timestamps = sampleTimestamps(startSec, endSec, fps, maxFrames);
        const rawEdge = call.frames?.size
            ? Math.max(call.frames.size.width, call.frames.size.height)
            : 1024;
        const requestedEdge = Number.isFinite(rawEdge) && rawEdge > 0 ? Math.round(rawEdge) : 1024;
        const maxEdge = Math.max(1, Math.min(requestedEdge, options.imageBudget.maxEdge));
        for (const t of timestamps) {
            if (options.signal?.aborted)
                break;
            try {
                const { frame } = await api.call("video.frame_at_time", { time: Math.round(t * 1000) }, options.signal);
                const rendered = await api.call("video.frame", {
                    frame,
                    subtitles: ctx?.burned ?? true,
                    ...(ctx?.document !== undefined ? { document: ctx.document } : {}),
                    ...(ctx?.line !== undefined ? { line: ctx.line } : {}),
                    ...(call.frames?.crop ? { crop: call.frames.crop } : {}),
                    maxEdge,
                    maxPixels: options.imageBudget.maxPixels,
                }, options.signal);
                const png = pngFromBgra(rendered.width, rendered.height, Buffer.from(rendered.data, "base64"));
                framesOut.push({
                    timestampSeconds: t,
                    imageUrl: `data:image/png;base64,${Buffer.from(png).toString("base64")}`,
                });
            } catch (error) {
                errors.push(`frame@${t}s: ${error instanceof Error ? error.message : String(error)}`);
            }
        }
    }

    if (wantsAudio && !options.signal?.aborted) {
        const startMs = Math.round(startSec * 1000);
        const rawEndMs = Math.round(endSec * 1000);
        const endMs = Math.max(startMs + 25, Math.min(rawEndMs, startMs + maxAudioMs));
        try {
            const audio = await api.call("media.extract_audio", {
                startMs,
                endMs,
                format: "wav",
                inlineAudio: true,
            }, options.signal);
            if (audio.data) {
                audioOut = {
                    startSeconds: startSec,
                    audioUrl: `data:${audio.mimeType};base64,${audio.data}`,
                };
            } else {
                errors.push("audio slice exceeded inline limit");
            }
        } catch (error) {
            errors.push(`audio: ${error instanceof Error ? error.message : String(error)}`);
        }
    }

    if (framesOut.length === 0 && !audioOut) {
        return {
            type: "videoReadOutput",
            callId: call.callId,
            execution: "client",
            error: errors.length > 0 ? errors.join("; ") : "No frames or audio could be read for the requested range.",
        };
    }

    return {
        type: "videoReadOutput",
        callId: call.callId,
        execution: "client",
        ...(framesOut.length > 0 ? { frames: framesOut } : {}),
        ...(audioOut ? { audio: audioOut } : {}),
    };
}
