import { describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { generate, kTypesFile, readReference } from "../../tools/gen-api";
import { kCatalogue as kOwn, kGroups } from "../../src/tools/catalogue";

const reference = readReference();
const access = new Map(reference.operations.map((op) => [op.name, op.access]));

function walk(value: unknown, visit: (key: string, value: unknown) => void): void {
    if (Array.isArray(value))
        return value.forEach((item) => walk(item, visit));
    if (typeof value !== "object" || value === null)
        return;
    for (const [key, child] of Object.entries(value)) {
        visit(key, child);
        walk(child, visit);
    }
}

describe("the generated types", () => {
    test("match HA1's reference; run `bun tools/gen-api.ts` after changing src/api/data/reference-v1.json", () => {
        expect(readFileSync(kTypesFile, "utf8")).toBe(generate(reference));
    });
});

describe("the tool catalogue", () => {
    test("places every HA1 operation, so a new one is a decision", () => {
        expect(kOwn.unplacedOperations()).toEqual([]);
    });

    test("names fit every provider's rule and are unique", () => {
        const names = kOwn.entries.map((e) => e.tool.name);
        for (const name of names)
            expect(name).toMatch(/^[a-zA-Z0-9_-]{1,64}$/);
        expect(new Set(names).size).toBe(names.length);
    });

    test("offers about twenty core tools, searching and commands among them", () => {
        const core = kOwn.entries.filter((e) => e.group === "core").map((e) => e.tool.name);
        expect(core.length).toBeGreaterThanOrEqual(15);
        expect(core.length).toBeLessThanOrEqual(25);
        expect(core).toEqual(expect.arrayContaining(["search_tools", "search_commands", "run_command", "documents_list",
            "lines_find", "document_apply"]));
        for (const entry of kOwn.entries)
            expect(Object.keys(kGroups)).toContain(entry.group);
    });

    test("takes each read and write mark from HA1 with full 2026-07-28 annotations and outputSchema", () => {
        for (const entry of kOwn.entries) {
            const ann = entry.tool.annotations;
            expect(typeof ann.readOnlyHint).toBe("boolean");
            expect(typeof ann.destructiveHint).toBe("boolean");
            expect(typeof ann.idempotentHint).toBe("boolean");
            expect(typeof ann.openWorldHint).toBe("boolean");
            if (entry.operation) {
                const isRead = access.get(entry.operation) === "read";
                expect(ann.readOnlyHint).toBe(isRead);
                if (isRead) {
                    expect(ann.destructiveHint).toBe(false);
                    expect(ann.idempotentHint).toBe(true);
                }
            }
            expect(entry.tool._meta["hikari/group"]).toBe(entry.group);
            expect(entry.tool.outputSchema?.type).toBe("object");
            walk(entry.tool.outputSchema, (key) => {
                expect(key).not.toBe("$ref");
                expect(key).not.toBe("const");
            });
        }
        const byName = new Map(kOwn.entries.map((e) => [e.tool.name, e]));
        expect(byName.get("run_command")!.tool.annotations).toEqual({
            readOnlyHint: false, destructiveHint: true, idempotentHint: false, openWorldHint: true,
        });
        expect(byName.get("document_apply")!.tool.annotations).toEqual({
            readOnlyHint: false, destructiveHint: false, idempotentHint: false, openWorldHint: false,
        });
        expect(byName.get("selection_set")!.tool.annotations).toEqual({
            readOnlyHint: false, destructiveHint: false, idempotentHint: true, openWorldHint: false,
        });
        expect(byName.get("vcs_discard")!.tool.annotations).toEqual({
            readOnlyHint: false, destructiveHint: true, idempotentHint: true, openWorldHint: false,
        });
        expect(byName.get("vcs_push")!.tool.annotations).toEqual({
            readOnlyHint: false, destructiveHint: true, idempotentHint: false, openWorldHint: true,
        });
        expect(byName.get("hosts_pull_requests")!.tool.annotations).toEqual({
            readOnlyHint: true, destructiveHint: false, idempotentHint: true, openWorldHint: true,
        });
        expect(byName.get("search_tools")!.tool.annotations).toEqual({
            readOnlyHint: true, destructiveHint: false, idempotentHint: true, openWorldHint: false,
        });
    });

    test("offers AI-written Lua as a searchable write that carries the whole script", () => {
        const run = kOwn.entries.find((e) => e.tool.name === "automation_run")!;
        expect(run.operation).toBe("automation.run");
        expect(run.group).toBe("automation");
        expect(run.tool.annotations.readOnlyHint).toBe(false);
        expect(run.tool.description).toContain("approves");
        expect((run.tool.inputSchema as any).required).toEqual(["name", "script"]);
    });

    test("gives self-contained object schemas without const, which Gemini refuses", () => {
        for (const { tool } of kOwn.entries) {
            expect(tool.inputSchema.type).toBe("object");
            expect(tool.inputSchema.properties).toBeDefined();
            walk(tool.inputSchema, (key) => {
                expect(key).not.toBe("$ref");
                expect(key).not.toBe("const");
            });
        }
        const apply = kOwn.entries.find((e) => e.tool.name === "document_apply")!.tool.inputSchema as any;
        expect(apply.properties.document).toMatchObject({ type: "integer", minimum: 1, description: "Defaults to the active Document." });
        expect(apply.properties.edits.items.oneOf[0].properties.op).toEqual({ enum: ["set_line"] });
    });

    test("offers the plugin tools and formats_list in plugins, with install and run writing", () => {
        const plugins = kOwn.entries.filter((e) => e.group === "plugins");
        expect(plugins.map((e) => e.tool.name).sort()).toEqual(["formats_list", "plugins_install", "plugins_list",
            "plugins_manifest", "plugins_review", "plugins_run"]);
        expect(plugins.filter((e) => !e.tool.annotations.readOnlyHint).map((e) => e.tool.name).sort())
            .toEqual(["plugins_install", "plugins_run"]);
        for (const name of ["plugins_install", "plugins_review"]) {
            const schema = plugins.find((e) => e.tool.name === name)!.tool.inputSchema as any;
            expect(Object.keys(schema.properties)).toEqual(["file"]);
        }
    });

    test("offers the graph and generated line tools in effects, with the ones that change a file writing", () => {
        const effects = kOwn.entries.filter((e) => e.group === "effects");
        expect(effects.map((e) => e.tool.name).sort()).toEqual(["effects_apply", "effects_edit", "effects_graph",
            "effects_graphs", "effects_preview", "effects_save", "generated_bake", "generated_remove",
            "generated_reroll", "generated_update_rules", "nodes_catalogue", "nodes_validate"]);
        expect(effects.filter((e) => !e.tool.annotations.readOnlyHint).map((e) => e.tool.name).sort())
            .toEqual(["effects_apply", "effects_save", "generated_bake", "generated_remove", "generated_reroll",
                "generated_update_rules"]);
    });

    test("offers the karaoke tools in karaoke, with the templater's apply and the aligner as writes", () => {
        const karaoke = kOwn.entries.filter((e) => e.group === "karaoke").map((e) => e.tool.name).sort();
        expect(karaoke).toEqual(["audio_peaks", "karaoke_align", "karaoke_apply_template", "karaoke_check",
            "karaoke_furigana", "karaoke_kanji", "karaoke_onsets", "karaoke_snap", "karaoke_split", "karaoke_syllables",
            "karaoke_template_preview", "karaoke_time"]);
        expect(kOwn.entries.find((e) => e.tool.name === "karaoke_apply_template")!.tool.annotations.readOnlyHint).toBe(false);
        expect(kOwn.entries.find((e) => e.tool.name === "karaoke_snap")!.tool.annotations.readOnlyHint).toBe(true);
    });

    test("offers the frame tools and the solvers in typeset, with full instead of maxPixels on video_frame", () => {
        const typeset = kOwn.entries.filter((e) => e.group === "typeset").map((e) => e.tool.name).sort();
        expect(typeset).toEqual(["typeset_apply", "typeset_check", "typeset_clip", "typeset_drawing", "typeset_hydra",
            "typeset_perspective", "typeset_shift", "video_colours", "video_frame", "video_ink_bounds", "video_keyframes",
            "video_set_keyframes"]);
        expect(kOwn.entries.find((e) => e.tool.name === "typeset_apply")!.tool.annotations.readOnlyHint).toBe(false);
        expect(kOwn.entries.find((e) => e.tool.name === "typeset_perspective")!.tool.annotations.readOnlyHint).toBe(true);
        const frame = kOwn.entries.find((e) => e.tool.name === "video_frame")!.tool.inputSchema as any;
        expect(Object.keys(frame.properties).sort()).toEqual(["crop", "document", "frame", "full", "line", "maxEdge", "subtitles"]);
        expect(frame.properties.full.type).toBe("boolean");
        expect(frame.additionalProperties).toBe(false);
    });

    test("offers font management tools in fonts with 2026-07-28 annotations and outputSchema", () => {
        const fonts = kOwn.entries.filter((e) => e.group === "fonts");
        expect(fonts.map((e) => e.tool.name).sort()).toEqual([
            "fonts_attach", "fonts_audit", "fonts_check_coverage", "fonts_collect", "fonts_list", "fonts_search",
        ]);
        const byName = new Map(fonts.map((e) => [e.tool.name, e.tool]));
        for (const name of ["fonts_list", "fonts_audit", "fonts_check_coverage", "fonts_search"]) {
            expect(byName.get(name)!.annotations).toEqual({
                readOnlyHint: true, destructiveHint: false, idempotentHint: true, openWorldHint: false,
            });
            expect(byName.get(name)!.outputSchema?.type).toBe("object");
        }
        for (const name of ["fonts_collect", "fonts_attach"]) {
            expect(byName.get(name)!.annotations).toEqual({
                readOnlyHint: false, destructiveHint: true, idempotentHint: true, openWorldHint: false,
            });
            expect(byName.get(name)!.outputSchema?.type).toBe("object");
        }
    });

    test("offers timing and forced alignment tools in timing with 2026-07-28 annotations and outputSchema", () => {
        const timing = kOwn.entries.filter((e) => e.group === "timing");
        expect(timing.map((e) => e.tool.name).sort()).toEqual([
            "align_run", "audio_silence_segments", "timing_apply_lead", "timing_fix_overlaps", "timing_snap_to_keyframes",
        ]);
        const byName = new Map(timing.map((e) => [e.tool.name, e.tool]));
        expect(byName.get("audio_silence_segments")!.annotations).toEqual({
            readOnlyHint: true, destructiveHint: false, idempotentHint: true, openWorldHint: false,
        });
        for (const name of ["timing_snap_to_keyframes", "timing_fix_overlaps"]) {
            expect(byName.get(name)!.annotations).toEqual({
                readOnlyHint: false, destructiveHint: false, idempotentHint: true, openWorldHint: false,
            });
        }
        for (const name of ["timing_apply_lead", "align_run"]) {
            expect(byName.get(name)!.annotations).toEqual({
                readOnlyHint: false, destructiveHint: false, idempotentHint: false, openWorldHint: false,
            });
        }
        for (const entry of timing)
            expect(entry.tool.outputSchema?.type).toBe("object");
    });

    test("offers read-only QC, linguistic and script compare tools in the lazy qc group with full annotations and outputSchema", () => {
        const qc = kOwn.entries.filter((e) => e.group === "qc");
        expect(qc.map((e) => e.tool.name).sort()).toEqual([
            "document_compare", "grammar_check", "japanese_tokenize", "qc_audit", "spelling_check",
        ]);
        for (const entry of qc) {
            expect(entry.tool.annotations).toEqual({
                readOnlyHint: true, destructiveHint: false, idempotentHint: true, openWorldHint: false,
            });
            expect(entry.tool.outputSchema?.type).toBe("object");
        }
    });

    test("offers visual typesetting, motion tracking, and image tracing tools in lazy visual group", () => {
        const visual = kOwn.entries.filter((e) => e.group === "visual");
        expect(visual.map((e) => e.tool.name).sort()).toEqual([
            "motion_apply_tracking", "motion_inspect", "node_trace_image",
            "visual_measure_text_bbox", "visual_sample_frame_color", "visual_solve_perspective",
        ]);
        const byName = new Map(visual.map((e) => [e.tool.name, e.tool]));
        for (const name of [
            "visual_sample_frame_color", "visual_measure_text_bbox", "visual_solve_perspective", "motion_inspect",
        ]) {
            expect(byName.get(name)!.annotations).toEqual({
                readOnlyHint: true, destructiveHint: false, idempotentHint: true, openWorldHint: false,
            });
            expect(byName.get(name)!.outputSchema?.type).toBe("object");
        }
        for (const name of ["motion_apply_tracking", "node_trace_image"]) {
            expect(byName.get(name)!.annotations).toEqual({
                readOnlyHint: false, destructiveHint: false, idempotentHint: false, openWorldHint: false,
            });
            expect(byName.get(name)!.outputSchema?.type).toBe("object");
        }
    });

    test("offers workspace tools in workspace group and marks vcs_stage/vcs_commit destructive without amend", () => {
        const workspace = kOwn.entries.filter((e) => e.group === "workspace");
        expect(workspace.map((e) => e.tool.name).sort()).toEqual([
            "document_export", "document_reload", "document_resample",
            "project_list_files", "project_open_document", "project_status",
        ]);
        const byWs = new Map(workspace.map((e) => [e.tool.name, e.tool]));
        for (const name of ["project_status", "project_list_files"]) {
            expect(byWs.get(name)!.annotations).toEqual({
                readOnlyHint: true, destructiveHint: false, idempotentHint: true, openWorldHint: false,
            });
            expect(byWs.get(name)!.outputSchema?.type).toBe("object");
        }
        expect(byWs.get("project_open_document")!.annotations).toEqual({
            readOnlyHint: false, destructiveHint: false, idempotentHint: true, openWorldHint: false,
        });
        expect(byWs.get("document_resample")!.annotations).toEqual({
            readOnlyHint: false, destructiveHint: false, idempotentHint: false, openWorldHint: false,
        });
        expect(byWs.get("document_export")!.annotations).toEqual({
            readOnlyHint: false, destructiveHint: true, idempotentHint: true, openWorldHint: false,
        });

        const byName = new Map(kOwn.entries.map((e) => [e.tool.name, e.tool]));
        expect(byName.get("vcs_stage")!.annotations).toEqual({
            readOnlyHint: false, destructiveHint: true, idempotentHint: true, openWorldHint: false,
        });
        expect(byName.get("vcs_commit")!.annotations).toEqual({
            readOnlyHint: false, destructiveHint: true, idempotentHint: false, openWorldHint: false,
        });
        const commitSchema = byName.get("vcs_commit")!.inputSchema as any;
        expect(commitSchema.properties.amend).toBeUndefined();
    });

    test("offers the macro list but no plugin-only operation and no raw frame batches", () => {
        const names = kOwn.entries.map((e) => e.tool.name);
        expect(kOwn.entries.find((e) => e.tool.name === "automation_macros")!.group).toBe("automation");
        for (const name of ["automation_run_macro", "vcs_refs", "vcs_show", "marks_set", "marks_clear", "marks_list",
            "presence_set_text", "video_frames", "programs_run", "programs_start", "programs_send", "programs_stop"])
            expect(names).not.toContain(name);
    });

    test("names tools, not HA1 operations, in every description", () => {
        const operations = reference.operations.map((op) => op.name);
        for (const { tool } of kOwn.entries) {
            const texts = [tool.description];
            walk(tool.inputSchema, (key, value) => {
                if (key === "description" && typeof value === "string")
                    texts.push(value);
            });
            for (const text of texts)
                for (const name of operations)
                    expect(text).not.toContain(name);
        }
        const run = kOwn.entries.find((e) => e.tool.name === "run_command")!.tool.inputSchema as any;
        expect(run.properties.command.description).toBe("A command id from search_commands.");
    });
});
