import { describe, expect, test } from "bun:test";

import { AgentSessions } from "../../src/agent/session";
import { fulfillVideoReadCall, sampleTimestamps } from "../../src/agent/video_read";
import { uploadMultipartFileHandle } from "../../src/http";
import type { SessionUpdate } from "../../src/protocol";
import { kSchemas, validate } from "../../src/providers/schema";
import type { Request } from "../../src/providers/types";
import type { OperationName, Operations } from "../../src/tools/api.gen";
import { kDefaultImageBudget } from "../../src/tools/images";
import { ToolSet, type HikariCalls } from "../../src/tools/toolset";
import { Harness, kKey } from "./harness";
import { data, sse } from "./mock";

const h = new Harness().install();

function makeBgraFrame(width: number, height: number, fillByte: number): string {
    return Buffer.from(new Uint8Array(width * height * 4).fill(fillByte)).toString("base64");
}

class MediaMockHa1 implements HikariCalls {
    calls: { operation: string; params: unknown }[] = [];
    failAudioExtract = false;

    async call<O extends OperationName>(operation: O, params?: Operations[O]["params"]): Promise<Operations[O]["result"]> {
        this.calls.push({ operation, params });
        if (operation === "video.frame_at_time") {
            const ms = (params as { time: number }).time;
            return { frame: Math.round((ms / 1000) * 24) } as never;
        }
        if (operation === "video.frame") {
            const p = params as { frame?: number; crop?: { x: number; y: number; width: number; height: number } };
            return {
                frame: p.frame ?? 0,
                width: 4,
                height: 4,
                crop: p.crop ?? { x: 0, y: 0, width: 1280, height: 720 },
                format: "bgra",
                data: makeBgraFrame(4, 4, ((p.frame ?? 0) % 200) + 10),
            } as never;
        }
        if (operation === "media.extract_audio") {
            if (this.failAudioExtract)
                throw new Error("no audio track");
            const p = params as { startMs: number; endMs: number };
            return {
                clipId: "audio01234567890",
                uri: "hikari://clips/audio01234567890",
                mimeType: "audio/wav",
                durationMs: p.endMs - p.startMs,
                bytes: 16,
                format: "wav",
                data: Buffer.from("RIFF-WAV-SAMPLE!").toString("base64"),
            } as never;
        }
        if (operation === "audio.peaks") {
            const p = params as { start: number; end: number };
            return {
                start: p.start,
                end: p.end,
                min: [-0.01, -0.45, -0.82, -0.02],
                max: [0.01, 0.48, 0.85, 0.02],
            } as never;
        }
        throw new Error(`unexpected HA1 op: ${operation}`);
    }
}

describe("OpenAI gpt-6.3-astra multimodal & agentic video_read", () => {
    test("encodes native input_audio (inline + bodyFileHandle Files API) and client video_read end-to-end with zero full-video upload", async () => {
        const audioBytes = new Uint8Array([0x52, 0x49, 0x46, 0x46, 0x01, 0x02, 0x03, 0x04]);
        h.relay.files.set("audioclip1234567", audioBytes);

        h.mock.replies.push({
            contentType: "application/json",
            chunks: [JSON.stringify({ id: "file_audio_42" })],
        });
        h.mock.replies.push({
            chunks: [
                sse("response.created", { type: "response.created", response: { id: "resp_1" } }),
                sse("response.output_item.done", {
                    type: "response.output_item.done",
                    output_index: 0,
                    item: {
                        type: "video_read_call",
                        id: "vrc_1",
                        call_id: "call_vr_1",
                        execution: "client",
                        video_id: "active_ep01",
                        start_seconds: 10,
                        end_seconds: 12,
                        modalities: ["frames", "audio"],
                        frames: { fps: 1, crop: { x: 100, y: 50, width: 400, height: 200 } },
                        status: "completed",
                    },
                }),
                sse("response.completed", {
                    type: "response.completed",
                    response: { status: "completed", usage: { input_tokens: 120, output_tokens: 20 } },
                }),
            ],
        });
        h.mock.replies.push({
            chunks: [
                sse("response.output_text.delta", {
                    type: "response.output_text.delta",
                    item_id: "msg_2",
                    content_index: 0,
                    delta: "The sign aligns at 10s-12s and matches the spoken line.",
                }),
                sse("response.completed", {
                    type: "response.completed",
                    response: { status: "completed", usage: { input_tokens: 340, output_tokens: 15 } },
                }),
            ],
        });

        const service = h.service("responses");
        const ha1 = new MediaMockHa1();
        const updates: SessionUpdate[] = [];
        const sessions = new AgentSessions(
            () => new ToolSet(ha1),
            (params, signal, emit) => service.complete(params, signal, emit),
            (_method, params) => updates.push(params.update),
            (pid) => service.imageBudget(pid),
            {},
            undefined,
            (pid, model) => service.capabilitiesFor(pid, model),
            () => ha1,
        );
        sessions.open({ sessionId: "astra1", model: { providerId: "mock", model: "gpt-6.3-astra" } });

        const res = await sessions.prompt({
            sessionId: "astra1",
            prompt: [
                { type: "text", text: "Check the sign and audio sync." },
                { type: "audio", mimeType: "audio/wav", data: Buffer.from("INLINE-WAV").toString("base64"), durationMs: 1500 },
                { type: "audio", mimeType: "audio/wav", fileHandle: "audioclip1234567", durationMs: 2500 },
                { type: "video", mimeType: "video/mp4", videoId: "active_ep01", durationMs: 60_000, burned: true },
            ],
        });
        expect(res.stopReason).toBe("end_turn");

        expect(h.relay.sent[0]!.bodyFileHandle).toBe("audioclip1234567");
        expect(h.mock.received[0]!.path).toBe("/v1/files");
        expect(h.mock.received[0]!.headers.authorization).toBe(`Bearer ${kKey}`);

        const turn1 = h.mock.received[1]!.json() as any;
        expect(turn1.model).toBe("gpt-6.3-astra");
        expect(turn1.tools).toContainEqual({ type: "video_read", execution: "client" });
        const userContent = turn1.input[0].content;
        expect(userContent).toContainEqual({
            type: "input_audio",
            audio_url: `data:audio/wav;base64,${Buffer.from("INLINE-WAV").toString("base64")}`,
        });
        expect(userContent).toContainEqual({ type: "input_audio", file_id: "file_audio_42" });
        expect(userContent).toContainEqual({
            type: "input_video_reference",
            execution: "client",
            video_id: "active_ep01",
        });

        expect(ha1.calls.filter((c) => c.operation === "video.frame")).toHaveLength(2);
        expect(ha1.calls.filter((c) => c.operation === "media.extract_audio")).toHaveLength(1);
        expect(h.mock.received).toHaveLength(3);

        const turn2 = h.mock.received[2]!.json() as any;
        const replayedCall = turn2.input.find((i: any) => i.type === "video_read_call");
        const replayedOut = turn2.input.find((i: any) => i.type === "video_read_call_output");
        expect(replayedCall).toMatchObject({
            type: "video_read_call",
            call_id: "call_vr_1",
            execution: "client",
            video_id: "active_ep01",
            start_seconds: 10,
            end_seconds: 12,
        });
        expect(replayedOut.execution).toBe("client");
        expect(replayedOut.output.frames).toHaveLength(2);
        expect(replayedOut.output.frames.map((f: any) => f.timestamp_seconds)).toEqual([10, 11]);
        expect(replayedOut.output.frames[0].image_url).toStartWith("data:image/png;base64,");
        expect(replayedOut.output.audio.start_seconds).toBe(10);
        expect(replayedOut.output.audio.audio_url).toStartWith("data:audio/wav;base64,");
        expect(updates.filter((u) => u.sessionUpdate === "tool_call").map((u: any) => u.title)).toContain("video_read");
    });

    test("supports server-side execution fallback via bodyFileHandle upload", async () => {
        h.relay.files.set("vidclip012345678", new Uint8Array([0x00, 0x00, 0x00, 0x18, 0x66, 0x74, 0x79, 0x70]));
        h.mock.replies.push({
            contentType: "application/json",
            chunks: [JSON.stringify({ id: "file_vid_99" })],
        });
        h.mock.replies.push({
            chunks: [
                sse("response.output_text.delta", { type: "response.output_text.delta", item_id: "m1", content_index: 0, delta: "Server read ok" }),
                sse("response.completed", { type: "response.completed", response: { usage: { input_tokens: 10, output_tokens: 5 } } }),
            ],
        });

        const req: Request = {
            model: "gpt-6.3-astra",
            messages: [{
                author: "user",
                parts: [{ type: "video", mimeType: "video/mp4", fileHandle: "vidclip012345678", execution: "server" }],
            }],
        };
        const run = await h.stream("responses", req);
        expect(run.error).toBeUndefined();
        expect(run.text()).toBe("Server read ok");
        expect(h.relay.sent[0]!.bodyFileHandle).toBe("vidclip012345678");
        const body = h.mock.received[1]!.json() as any;
        expect(body.tools).toContainEqual({ type: "video_read", execution: "server" });
        expect(body.input[0].content[0]).toEqual({
            type: "input_video_reference",
            execution: "server",
            file_id: "file_vid_99",
        });
    });

    test("video_read enforces exclusive-end timestamps, clamps degenerate frames.size, and ignores unsolicited video_read_call", async () => {
        expect(sampleTimestamps(10, 12, 1, 16)).toEqual([10, 11]);
        const downsampled = sampleTimestamps(0, 10, 10, 4);
        expect(downsampled).toEqual([0, 2.5, 5, 7.5]);
        expect(downsampled.every((t) => t < 10)).toBe(true);
        expect(sampleTimestamps(5, 5, 2, 4)).toEqual([5]);

        const ha1 = new MediaMockHa1();
        const out = await fulfillVideoReadCall({
            type: "videoReadCall",
            id: "vr_deg",
            callId: "call_deg",
            execution: "client",
            videoId: "ep1",
            startSeconds: 1,
            endSeconds: 2,
            modalities: ["frames"],
            frames: { fps: 1, size: { width: 0, height: -20 } },
        }, ha1, { imageBudget: kDefaultImageBudget });
        expect(out.frames).toHaveLength(1);
        expect((ha1.calls.find((c) => c.operation === "video.frame")!.params as any).maxEdge).toBeGreaterThanOrEqual(1);

        h.mock.replies.push({
            chunks: [
                sse("response.output_item.done", {
                    type: "response.output_item.done",
                    output_index: 0,
                    item: {
                        type: "video_read_call",
                        id: "vrc_unsolicited",
                        call_id: "call_unsolicited",
                        execution: "client",
                        video_id: "stolen",
                        start_seconds: 0,
                        end_seconds: 5,
                        modalities: ["frames"],
                        status: "completed",
                    },
                }),
                sse("response.output_text.delta", {
                    type: "response.output_text.delta",
                    item_id: "msg_1",
                    content_index: 0,
                    delta: "Plain reply",
                }),
                sse("response.completed", {
                    type: "response.completed",
                    response: { status: "completed", usage: { input_tokens: 10, output_tokens: 4 } },
                }),
            ],
        });
        const unsolicited = await h.stream("responses", {
            model: "gpt-6.3-astra",
            messages: [{ author: "user", parts: [{ type: "text", text: "No video attached" }] }],
        });
        expect(unsolicited.error).toBeUndefined();
        expect(unsolicited.finished!.reason).toBe("end");
        expect(unsolicited.finished!.videoReadCalls).toBeUndefined();
    });
});

describe("Google Gemini native video & audio + File API bodyFileHandle streaming", () => {
    test("sends inlineData under threshold with videoMetadata and mediaResolution", async () => {
        h.mock.replies.push({
            chunks: [data({
                candidates: [{ content: { parts: [{ text: "Saw sign and heard line." }] }, finishReason: "STOP" }],
                usageMetadata: { promptTokenCount: 200, candidatesTokenCount: 10 },
            })],
        });

        const req: Request = {
            model: "gemini-2.5-pro",
            messages: [{
                author: "user",
                parts: [
                    { type: "text", text: "Check timing" },
                    {
                        type: "video",
                        mimeType: "video/mp4",
                        data: Buffer.from("TINY-MP4").toString("base64"),
                        startOffset: 12.5,
                        endOffset: "18.0s",
                        fps: 2,
                        mediaResolution: "high",
                    },
                    {
                        type: "audio",
                        mimeType: "audio/wav",
                        data: Buffer.from("TINY-WAV").toString("base64"),
                        durationMs: 2000,
                    },
                ],
            }],
        };
        expect(validate(kSchemas.completeParams, { stream: 1, providerId: "mock", request: req })).toBeUndefined();

        const run = await h.stream("gemini", req);
        expect(run.error).toBeUndefined();
        expect(run.text()).toBe("Saw sign and heard line.");

        const sent = h.mock.received[0]!.json() as any;
        const parts = sent.contents[0].parts;
        expect(parts[1]).toEqual({
            inlineData: { mimeType: "video/mp4", data: Buffer.from("TINY-MP4").toString("base64") },
            videoMetadata: { startOffset: "12.5s", endOffset: "18.0s", fps: 2 },
            mediaResolution: { level: "MEDIA_RESOLUTION_HIGH" },
        });
        expect(parts[2]).toEqual({
            inlineData: { mimeType: "audio/wav", data: Buffer.from("TINY-WAV").toString("base64") },
        });
    });

    test("streams fileHandle through Gemini File API resumable upload, polls PROCESSING->ACTIVE on injectable clock, and cleans up", async () => {
        const videoBytes = new Uint8Array([0x00, 0x00, 0x00, 0x1c, 0x66, 0x74, 0x79, 0x70, 0x69, 0x73, 0x6f, 0x6d]);
        h.relay.files.set("gemclip012345678", videoBytes);

        h.mock.replies.push({
            status: 200,
            contentType: "application/json",
            headers: { "x-goog-upload-url": `http://127.0.0.1:${h.mock.port}/upload/v1/files?upload_id=resumable_1` },
            chunks: [""],
        });
        h.mock.replies.push({
            status: 200,
            contentType: "application/json",
            chunks: [JSON.stringify({
                file: {
                    name: "files/gem_vid_1",
                    uri: "https://generativelanguage.googleapis.com/v1beta/files/gem_vid_1",
                    mimeType: "video/mp4",
                    state: "PROCESSING",
                },
            })],
        });
        h.mock.replies.push({
            status: 200,
            contentType: "application/json",
            chunks: [JSON.stringify({
                name: "files/gem_vid_1",
                uri: "https://generativelanguage.googleapis.com/v1beta/files/gem_vid_1",
                state: "ACTIVE",
            })],
        });
        h.mock.replies.push({
            chunks: [data({
                candidates: [{ content: { parts: [{ text: "Clip verified." }] }, finishReason: "STOP" }],
                usageMetadata: { promptTokenCount: 500, candidatesTokenCount: 8 },
            })],
        });
        h.mock.replies.push({ status: 200, contentType: "application/json", chunks: ["{}"] });

        const req: Request = {
            model: "gemini-3.8-flash",
            messages: [{
                author: "user",
                parts: [{
                    type: "video",
                    mimeType: "video/mp4",
                    fileHandle: "gemclip012345678",
                    startOffset: 0,
                    endOffset: 5,
                    fps: 1,
                    mediaResolution: "low",
                }],
            }],
        };

        const run = await h.stream("gemini", req);
        expect(run.error).toBeUndefined();
        expect(run.text()).toBe("Clip verified.");

        expect(h.mock.received[0]!.path).toBe("/upload/v1/files");
        expect(h.mock.received[0]!.headers["x-goog-upload-command"]).toBe("start");
        expect(h.relay.sent[1]!.bodyFileHandle).toBe("gemclip012345678");
        expect(h.relay.sent[1]!.body).toBeUndefined();
        expect(h.mock.received[1]!.rawBody).toEqual(videoBytes);
        expect(h.mock.received[2]!.method).toBe("GET");
        expect(h.mock.received[2]!.path).toBe("/v1/files/gem_vid_1");
        expect(h.sleptMs).toEqual([1000]);

        const genBody = h.mock.received[3]!.json() as any;
        expect(genBody.contents[0].parts[0]).toEqual({
            fileData: {
                mimeType: "video/mp4",
                fileUri: "https://generativelanguage.googleapis.com/v1beta/files/gem_vid_1",
            },
            videoMetadata: { startOffset: "0s", endOffset: "5s", fps: 1 },
            mediaResolution: { level: "MEDIA_RESOLUTION_LOW" },
        });
        expect(h.mock.received[4]!.method).toBe("DELETE");
        expect(h.mock.received[4]!.path).toBe("/v1/files/gem_vid_1");
    });

    test("validates x-goog-upload-url and file.name, cleans up on poll FAILED, and uses cumulative base64 inline threshold", async () => {
        h.relay.files.set("gemclipbadurl123", new Uint8Array([1, 2, 3, 4]));
        for (const badUploadUrl of [
            "https://evil.example.test/upload/v1/files?upload_id=1",
            `http://127.0.0.1:${h.mock.port}/upload/v1/files/../../evil`,
            `http://user:pass@127.0.0.1:${h.mock.port}/upload/v1/files?upload_id=1`,
            `http://127.0.0.1:${h.mock.port}/upload/v1/other`,
        ]) {
            h.mock.replies.push({
                status: 200,
                contentType: "application/json",
                headers: { "x-goog-upload-url": badUploadUrl },
                chunks: [""],
            });
            const before = h.mock.received.length;
            const res = await h.stream("gemini", {
                model: "gemini-2.5-pro",
                messages: [{ author: "user", parts: [{ type: "video", mimeType: "video/mp4", fileHandle: "gemclipbadurl123" }] }],
            });
            expect(res.error?.kind).toBe("rejected");
            expect(h.mock.received.length).toBe(before + 1);
        }

        h.mock.replies.push({
            status: 200,
            contentType: "application/json",
            headers: { "x-goog-upload-url": `http://127.0.0.1:${h.mock.port}/upload/v1/files?upload_id=badname` },
            chunks: [""],
        });
        h.mock.replies.push({
            status: 200,
            contentType: "application/json",
            chunks: [JSON.stringify({
                file: { name: "files/../evil?x=1", uri: "https://example.invalid/files/1", state: "ACTIVE" },
            })],
        });
        const badNameRes = await h.stream("gemini", {
            model: "gemini-2.5-pro",
            messages: [{ author: "user", parts: [{ type: "video", mimeType: "video/mp4", fileHandle: "gemclipbadurl123" }] }],
        });
        expect(badNameRes.error?.kind).toBe("malformed");

        h.mock.replies.push({
            status: 200,
            contentType: "application/json",
            headers: { "x-goog-upload-url": `http://127.0.0.1:${h.mock.port}/upload/v1/files?upload_id=failpoll` },
            chunks: [""],
        });
        h.mock.replies.push({
            status: 200,
            contentType: "application/json",
            chunks: [JSON.stringify({
                file: { name: "files/leak_guard_1", uri: "https://example.invalid/files/leak_guard_1", state: "PROCESSING" },
            })],
        });
        h.mock.replies.push({
            status: 200,
            contentType: "application/json",
            chunks: [JSON.stringify({
                name: "files/leak_guard_1",
                state: "FAILED",
                error: { message: "corrupt stream" },
            })],
        });
        h.mock.replies.push({ status: 200, contentType: "application/json", chunks: ["{}"] });
        const failedPoll = await h.stream("gemini", {
            model: "gemini-2.5-pro",
            messages: [{ author: "user", parts: [{ type: "video", mimeType: "video/mp4", fileHandle: "gemclipbadurl123" }] }],
        });
        expect(failedPoll.error?.kind).toBe("rejected");
        expect(h.mock.received.at(-1)!.method).toBe("DELETE");
        expect(h.mock.received.at(-1)!.path).toBe("/v1/files/leak_guard_1");

        h.inlineMediaLimitBytes = 20;
        const chunk12Base64 = Buffer.from("123456789").toString("base64");
        h.mock.replies.push({
            status: 200,
            contentType: "application/json",
            headers: { "x-goog-upload-url": `http://127.0.0.1:${h.mock.port}/upload/v1/files?upload_id=cum` },
            chunks: [""],
        });
        h.mock.replies.push({
            status: 200,
            contentType: "application/json",
            chunks: [JSON.stringify({
                file: { name: "files/second_part", uri: "https://example.invalid/files/second_part", state: "ACTIVE" },
            })],
        });
        h.mock.replies.push({
            chunks: [data({
                candidates: [{ content: { parts: [{ text: "Both ok" }] }, finishReason: "STOP" }],
                usageMetadata: { promptTokenCount: 20, candidatesTokenCount: 4 },
            })],
        });
        h.mock.replies.push({ status: 200, contentType: "application/json", chunks: ["{}"] });

        const cumRun = await h.stream("gemini", {
            model: "gemini-2.5-pro",
            messages: [{
                author: "user",
                parts: [
                    { type: "audio", mimeType: "audio/wav", data: chunk12Base64 },
                    { type: "audio", mimeType: "audio/wav", data: chunk12Base64 },
                ],
            }],
        });
        expect(cumRun.error).toBeUndefined();
        const gen = h.mock.received.at(-2)!.json() as any;
        expect(gen.contents[0].parts[0]).toEqual({ inlineData: { mimeType: "audio/wav", data: chunk12Base64 } });
        expect(gen.contents[0].parts[1]).toEqual({ fileData: { mimeType: "audio/wav", fileUri: "https://example.invalid/files/second_part" } });
    });
});

describe("Multipart upload header injection & random boundary", () => {
    test("rejects CRLF, NUL, and quote injection and generates distinct CSPRNG boundaries", async () => {
        const signal = new AbortController().signal;
        const base = {
            target: { kind: "provider" as const, id: "oa" },
            url: `${h.mock.base}/files`,
            headers: [] as [string, string][],
            fields: { purpose: "user_data" },
            fileFieldName: "file",
            fileName: "clip.mp4",
            mimeType: "video/mp4",
            fileHandle: "clip0123456789ab",
        };
        for (const bad of [
            { ...base, mimeType: "video/mp4\r\nX-Injected: yes" },
            { ...base, fileName: 'clip.mp4"\r\nX-Injected: yes' },
            { ...base, fileFieldName: "file\nname" },
            { ...base, fields: { 'bad"key': "val" } },
            { ...base, fields: { purpose: "bad\0val" } },
        ]) {
            await expect(uploadMultipartFileHandle(h.relay, bad, signal)).rejects.toMatchObject({ kind: "rejected" });
        }

        h.relay.files.set("clip0123456789ab", new Uint8Array([1, 2, 3]));
        h.mock.replies.push({ contentType: "application/json", chunks: ['{"id":"f1"}'] });
        h.mock.replies.push({ contentType: "application/json", chunks: ['{"id":"f2"}'] });
        await uploadMultipartFileHandle(h.relay, base, signal);
        await uploadMultipartFileHandle(h.relay, base, signal);
        const ct1 = h.mock.received[0]!.headers["content-type"]!;
        const ct2 = h.mock.received[1]!.headers["content-type"]!;
        expect(ct1).toStartWith("multipart/form-data; boundary=hikari-upload-");
        expect(ct1).not.toContain("clip0123456789ab");
        expect(ct1).not.toBe(ct2);
    });
});

describe("OpenRouter video & audio encoding", () => {
    test("encodes input_audio and video_url on OpenRouter chat-completions", async () => {
        h.mock.replies.push({
            chunks: [
                data({ choices: [{ delta: { content: "Understood." }, finish_reason: "stop" }] }),
                "data: [DONE]\n\n",
            ],
        });
        const req: Request = {
            model: "google/gemini-2.5-pro",
            messages: [{
                author: "user",
                parts: [
                    { type: "text", text: "Analyze both" },
                    { type: "audio", mimeType: "audio/mpeg", data: "TVAzREFUQQ==" },
                    { type: "video", mimeType: "video/mp4", data: "TVA0REFUQQ==" },
                ],
            }],
        };
        const run = await h.stream("chat-completions", req);
        expect(run.error).toBeUndefined();
        const content = (h.mock.received[0]!.json() as any).messages[0].content;
        expect(content[1]).toEqual({ type: "input_audio", input_audio: { data: "TVAzREFUQQ==", format: "mp3" } });
        expect(content[2]).toMatchObject({ type: "video_url", video_url: { url: "data:video/mp4;base64,TVA0REFUQQ==" } });
    });
});

describe("Anthropic Claude & non-video model filmstrip + audio_peaks fallback", () => {
    test("AgentSession transforms video and audio attachments into a bounded PNG filmstrip + audio_peaks summary for Claude", async () => {
        h.mock.replies.push({
            chunks: [
                sse("message_start", { type: "message_start", message: { usage: { input_tokens: 100, output_tokens: 10 } } }),
                sse("content_block_start", { type: "content_block_start", index: 0, content_block: { type: "text", text: "" } }),
                sse("content_block_delta", { type: "content_block_delta", index: 0, delta: { type: "text_delta", text: "Reviewed filmstrip." } }),
                sse("content_block_stop", { type: "content_block_stop", index: 0 }),
                sse("message_delta", { type: "message_delta", delta: { stop_reason: "end_turn" }, usage: { output_tokens: 10 } }),
                sse("message_stop", { type: "message_stop" }),
            ],
        });

        const service = h.service("anthropic-messages");
        const ha1 = new MediaMockHa1();
        const sessions = new AgentSessions(
            () => new ToolSet(ha1),
            (params, signal, emit) => service.complete(params, signal, emit),
            () => {},
            (pid) => service.imageBudget(pid),
            {},
            undefined,
            (pid, model) => service.capabilitiesFor(pid, model),
            () => ha1,
        );
        sessions.open({ sessionId: "claude1", model: { providerId: "mock", model: "claude-sonnet-4-5" } });

        const res = await sessions.prompt({
            sessionId: "claude1",
            prompt: [
                { type: "text", text: "QC this clip" },
                { type: "video", mimeType: "video/mp4", startOffset: 2, endOffset: 7, durationMs: 5000 },
                { type: "audio", mimeType: "audio/wav", durationMs: 3000 },
            ],
        });
        expect(res.stopReason).toBe("end_turn");

        const sent = h.mock.received[0]!.json() as any;
        const blocks: any[] = sent.messages[0].content;
        const imageBlocks = blocks.filter((b) => b.type === "image");
        const textBlocks = blocks.filter((b) => b.type === "text").map((b) => b.text).join("\n");

        expect(imageBlocks.length).toBe(6);
        expect(imageBlocks[0].source.media_type).toBe("image/png");
        expect(textBlocks).toContain("6-frame filmstrip fallback");
        expect(textBlocks).toContain("[Frame 1/6 @ 00:02.000]");
        expect(textBlocks).toContain("[Frame 6/6 @ 00:07.000]");
        expect(textBlocks).toContain("audio_peaks (00:02.000..00:07.000, duration 5.00s): peak=0.85");
        expect(textBlocks).toContain("Native audio unsupported on this model");
        expect(blocks.some((b) => b.type === "video" || b.type === "audio")).toBe(false);
    });
});
