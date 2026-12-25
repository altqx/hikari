import { describe, expect, test } from "bun:test";
import type { UiFocusHint } from "../../src/protocol";
import { FocusHintEmitter, focusHintFromToolCall, kFocusMinIntervalMs } from "../../src/tools/focus";
import { ToolSet, type HikariCalls } from "../../src/tools/toolset";
import type { OperationName, Operations } from "../../src/tools/api.gen";

describe("UiFocusHint extraction and throttling", () => {
    test("maps video, lines, audio, node graph, and style operations to typed hints", () => {
        expect(focusHintFromToolCall("video.frame_at_time", { time: 42_150 }, { frame: 1011 })).toEqual({
            kind: "seekVideo",
            timeMs: 42_150,
            label: "video.frame_at_time",
        });

        expect(focusHintFromToolCall("lines.get", { ids: [12, 14, 12] }, { revision: 1, lines: [] }, "typesetter-1")).toEqual({
            kind: "highlightLines",
            lineIds: [12, 14],
            scrollTo: 12,
            label: "lines.get",
            worker: "typesetter-1",
        });

        expect(focusHintFromToolCall("audio.peaks", { start: 1000, end: 3500 }, { start: 1000, end: 3500, min: [], max: [] })).toEqual({
            kind: "focusAudioRange",
            startMs: 1000,
            endMs: 3500,
            label: "audio.peaks",
        });

        expect(focusHintFromToolCall(
            "effects.edit",
            { graph: { name: "Opening Title" }, steps: [{ op: "set", node: "blur-1" }] },
            {},
        )).toEqual({
            kind: "focusNodeGraph",
            graphId: "Opening Title",
            nodeId: "blur-1",
            label: "effects.edit",
        });

        expect(focusHintFromToolCall(
            "document.apply",
            { name: "Update sign style", revision: 2, edits: [{ op: "set_style", name: "SignMain" }] },
            { revision: 3 },
        )).toEqual({
            kind: "focusStyle",
            styleName: "SignMain",
            label: "Update sign style",
        });
    });

    test("enforces 4 Hz (250 ms) throttling and suppresses identical consecutive hints", () => {
        let now = 0;
        const sent: UiFocusHint[] = [];
        const emitter = new FocusHintEmitter((hint) => sent.push(hint), () => now, kFocusMinIntervalMs);

        const h1: UiFocusHint = { kind: "seekVideo", timeMs: 1000, label: "video.frame_at_time" };
        const h2: UiFocusHint = { kind: "seekVideo", timeMs: 2000, label: "video.frame_at_time" };
        const h3: UiFocusHint = { kind: "seekVideo", timeMs: 3000, label: "video.frame_at_time" };

        expect(emitter.emit(h1)).toBe(true);
        now = 100;
        expect(emitter.emit(h2)).toBe(false);
        now = 249;
        expect(emitter.emit(h2)).toBe(false);
        now = 250;
        expect(emitter.emit(h2)).toBe(true);
        now = 1000;
        expect(emitter.emit(h2)).toBe(false);
        expect(emitter.emit(h3)).toBe(true);

        expect(sent).toEqual([h1, h2, h3]);
    });

    test("ToolSet emits throttled UiFocusHint events across tool calls", async () => {
        let now = 0;
        const sent: UiFocusHint[] = [];
        const emitter = new FocusHintEmitter((hint) => sent.push(hint), () => now);
        const api: HikariCalls = {
            async call<O extends OperationName>(operation: O, _params?: Operations[O]["params"]): Promise<Operations[O]["result"]> {
                if (operation === "lines.get")
                    return { revision: 1, lines: [{ id: 5, row: 5 }] } as Operations[O]["result"];
                if (operation === "video.frame_at_time")
                    return { frame: 100 } as Operations[O]["result"];
                if (operation === "audio.peaks")
                    return { start: 500, end: 1500, min: [], max: [] } as Operations[O]["result"];
                return {} as Operations[O]["result"];
            },
        };

        const tools = new ToolSet(api, undefined, [], {
            onFocusHint: (hint) => emitter.emit(hint),
            worker: "qc-verifier",
        });

        await tools.call("lines_get", { ids: [5, 6] });
        now = 100;
        await tools.call("video_frame_at_time", { time: 4000 });
        now = 300;
        await tools.call("audio_peaks", { start: 500, end: 1500 });

        expect(sent).toEqual([
            { kind: "highlightLines", lineIds: [5, 6], scrollTo: 5, label: "lines.get", worker: "qc-verifier" },
            { kind: "focusAudioRange", startMs: 500, endMs: 1500, label: "audio.peaks", worker: "qc-verifier" },
        ]);
    });
});
