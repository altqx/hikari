import { expect, test } from "bun:test";

import type { Model } from "../../src/providers/types";
import { Harness, kKey } from "./harness";

const h = new Harness().install();

test("the catalogue reads capabilities and prices", async () => {
    h.mock.replies.push({
        contentType: "application/json",
        chunks: [JSON.stringify({
            data: [
                {
                    id: "vendor/vision", name: "Vision", context_length: 200000,
                    architecture: { input_modalities: ["text", "image"] }, supported_parameters: ["tools", "temperature"],
                    pricing: {
                        prompt: "0.000003", completion: "0.000015", input_cache_read: "0.0000003",
                        input_cache_write: "0.00000375", input_cache_write_1h: "0.000006",
                    },
                },
                { id: "vendor/plain", architecture: { input_modalities: ["text"] }, supported_parameters: [] },
                { id: "claude-x", display_name: "Claude X", type: "model" },
                { name: "no id" },
            ],
        })],
    });
    const models = await h.models("chat-completions") as Model[];
    expect(models).toHaveLength(3);
    expect(models[0]!.capabilities).toEqual({ tools: true, vision: true, video: false, audio: false });
    expect(models[0]!.contextTokens).toBe(200000);
    expect(models[0]!.price!.input).toBeCloseTo(3.0, 9);
    expect(models[0]!.price!.output).toBeCloseTo(15.0, 9);
    expect(models[0]!.price!.cachedInput!).toBeCloseTo(0.3, 9);
    expect(models[0]!.price!.cacheWrite!).toBeCloseTo(3.75, 9);
    expect(models[0]!.price!.cacheWriteHour!).toBeCloseTo(6.0, 9);
    expect(models[1]!.price).toBeUndefined();
    expect(models[1]!.capabilities).toEqual({ tools: false, vision: false, video: false, audio: false });
    expect(models[1]!.name).toBe("vendor/plain");
    expect(models[2]!.name).toBe("Claude X");
    expect(models[2]!.capabilities).toBeUndefined();
    expect(h.mock.received[0]!.method).toBe("GET");
    expect(h.mock.received[0]!.path).toBe("/v1/models");

    h.mock.replies.push({ contentType: "application/json", chunks: ['{"data":[]}'] });
    expect(await h.models("anthropic-messages")).toEqual([]);
    expect(h.mock.received[1]!.path).toBe("/v1/models?limit=1000");
    expect(h.mock.received[1]!.headers["x-api-key"]).toBe(kKey);

    h.mock.replies.push({ status: 401, contentType: "application/json", chunks: ['{"error":{"message":"bad key"}}'] });
    expect(await h.models("responses")).toEqual({ kind: "unauthorized", httpStatus: 401, detail: "bad key" });
});

test("the Gemini catalogue lists generateContent models", async () => {
    h.mock.replies.push({
        contentType: "application/json",
        chunks: [JSON.stringify({
            models: [
                {
                    name: "models/gemini-x-flash", baseModelId: "gemini-x-flash", version: "001", displayName: "Gemini X Flash",
                    inputTokenLimit: 1048576, outputTokenLimit: 65536,
                    supportedGenerationMethods: ["generateContent", "countTokens", "createCachedContent"], thinking: true,
                },
                { name: "models/text-embedding", displayName: "Embedding", supportedGenerationMethods: ["embedContent"] },
                { name: "models/gemini-y", supportedGenerationMethods: ["generateContent"] },
            ],
            nextPageToken: "",
        })],
    });
    expect(await h.models("gemini")).toEqual([
        { id: "gemini-x-flash", name: "Gemini X Flash", contextTokens: 1048576 },
        { id: "gemini-y", name: "gemini-y" },
    ]);
    const r = h.mock.received[0]!;
    expect(r.method).toBe("GET");
    expect(r.path).toBe("/v1/models?pageSize=1000");
    expect(r.headers["x-goog-api-key"]).toBe(kKey);
    expect(r.path).not.toContain(kKey);
});

test("catalogue parses OpenRouter video/audio input_modalities and native Astra/Gemini capabilities", async () => {
    h.mock.replies.push({
        contentType: "application/json",
        chunks: [JSON.stringify({
            data: [
                {
                    id: "google/gemini-2.5-pro",
                    name: "Gemini 2.5 Pro",
                    architecture: { input_modalities: ["text", "image", "video", "audio"] },
                    supported_parameters: ["tools"],
                },
                {
                    id: "openai/gpt-audio-mini",
                    name: "GPT Audio Mini",
                    architecture: { input_modalities: ["text", "audio"] },
                    supported_parameters: ["tools"],
                },
                {
                    id: "gpt-6.3-astra",
                    name: "GPT-6.3 Astra",
                },
            ],
        })],
    });
    const models = await h.models("chat-completions") as Model[];
    expect(models[0]!.capabilities).toEqual({ tools: true, vision: true, video: true, audio: true });
    expect(models[1]!.capabilities).toEqual({ tools: true, vision: false, video: false, audio: true });
    expect(models[2]!.capabilities).toEqual({ tools: true, vision: true, video: true, audio: true, reasoning: true });

    h.mock.replies.push({
        contentType: "application/json",
        chunks: [JSON.stringify({
            models: [
                {
                    name: "models/gemini-2.5-flash",
                    displayName: "Gemini 2.5 Flash",
                    inputTokenLimit: 1048576,
                    supportedGenerationMethods: ["generateContent"],
                    thinking: true,
                },
                {
                    name: "models/gemini-3.8-pro",
                    displayName: "Gemini 3.8 Pro",
                    supportedGenerationMethods: ["generateContent"],
                },
            ],
        })],
    });
    const gemModels = await h.models("gemini") as Model[];
    expect(gemModels).toEqual([
        {
            id: "gemini-2.5-flash",
            name: "Gemini 2.5 Flash",
            contextTokens: 1048576,
            capabilities: { tools: true, vision: true, video: true, audio: true, reasoning: true },
        },
        {
            id: "gemini-3.8-pro",
            name: "Gemini 3.8 Pro",
            capabilities: { tools: true, vision: true, video: true, audio: true },
        },
    ]);
});
