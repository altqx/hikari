import type { OperationName } from "./api.gen";
import reference from "./api.json";
import { kDocumentScriptTool } from "./code_mode";
import { inline, type JsonSchema } from "./schema";
import { defaultAnnotations, tool, type Tool, type ToolAnnotations, type ToolOptions } from "./tool_def";

export { defaultAnnotations, tool, type Tool, type ToolAnnotations, type ToolOptions };

/** The core tools are always offered; the others come through search_tools. */
export const kGroups = {
    core: "Documents, lines, styles, selection, media info, files, commands.",
    typeset: "Typesetting: frames, ink bounds, colours, keyframes, tag solvers, render check.",
    visual: "Color, bbox, perspective, tracking, tracing.",
    fonts: "Fonts: list, search, coverage, audit, collect, attach.",
    qc: "QC & linguistics: audit, spelling, grammar, Japanese tokenize, compare.",
    translate: "Translation passes, glossary, characters, tag rules.",
    karaoke: "Karaoke: audio peaks, vocal onsets, syllables, kanji/furigana, templater, aligner.",
    timing: "Timing & alignment: silence, keyframe snap, overlaps, lead/shift, align.",
    automation: "Automation macros and AI-written Lua.",
    hss: ".hss check, patch, convert.",
    effects: "Node-effect catalogue, graphs, .hss generated lines.",
    plugins: "Plugins: manifests, commands, formats, approved installs.",
    git: "Git: status, diffs, commits, branches, stashes, push/pull, PRs.",
    media: "Media inspect, audio clips, MKV cut/mux, hardsub preview clips.",
    workspace: "Tabs, files, reload, resample, export.",
    app: "Panels, settings, Problems quick fixes.",
} as const;
export type Group = keyof typeof kGroups;

interface Placement {
    group: Group;
    /** The tool's name when it isn't the operation's with "." as "_". */
    name?: string;
    /** When the tool's answer isn't HA1's result as it is. */
    description?: string;
    /** When the tool takes other parameters than HA1's. */
    params?: (schema: JsonSchema) => JsonSchema;
    /** When the tool's structured result differs from HA1's raw result. */
    outputSchema?: JsonSchema;
    annotations?: Partial<Omit<ToolAnnotations, "readOnlyHint">>;
}

/** video.frame's parameters, less maxPixels, which the image budget sets, and with `full`. */
function frameParams(schema: JsonSchema): JsonSchema {
    const { maxPixels: _, ...properties } = schema.properties as Record<string, JsonSchema>;
    return {
        ...schema,
        properties: {
            ...properties,
            maxEdge: { ...properties.maxEdge, description: "Default 1024, and never more than the model takes." },
            full: {
                type: "boolean",
                description: "The whole frame. Without it or crop, the frame is cropped around the ink of line, or of " +
                    "every Line, with a margin, and whole when nothing is drawn.",
            },
        },
    };
}

/** Without `plugin`, which only names a package plugins.scaffold made. */
function grantedPackageParams(schema: JsonSchema): JsonSchema {
    const { oneOf: _, ...rest } = schema;
    const { file } = schema.properties as Record<string, JsonSchema>;
    return { ...rest, properties: { file }, required: ["file"] };
}

/** Without `amend`, which AI callers must not invoke. */
function commitParams(schema: JsonSchema): JsonSchema {
    const { amend: _, ...properties } = schema.properties as Record<string, JsonSchema>;
    return { ...schema, properties };
}

/** Where each HA1 operation is offered. An operation added to HA1 is offered once it is placed here. */
const kPlacements: Partial<Record<OperationName, Placement>> = {
    "documents.list": { group: "core" },
    "documents.get": { group: "core" },
    "lines.list": { group: "core" },
    "lines.get": { group: "core" },
    "lines.find": { group: "core" },
    "blocks.list": { group: "core" },
    "hss.check": { group: "hss" },
    "hss.patch": { group: "hss", annotations: { destructiveHint: false, idempotentHint: false } },
    "hss.convert": { group: "hss" },
    "generated.bake": { group: "effects", annotations: { destructiveHint: false, idempotentHint: false } },
    "generated.remove": { group: "effects", annotations: { destructiveHint: true, idempotentHint: true } },
    "generated.reroll": { group: "effects", annotations: { destructiveHint: false, idempotentHint: false } },
    "generated.update_rules": { group: "effects", annotations: { destructiveHint: false, idempotentHint: true } },
    "styles.list": { group: "core" },
    "info.list": { group: "core" },
    "selection.get": { group: "core" },
    "selection.set": { group: "core", annotations: { destructiveHint: false, idempotentHint: true } },
    "document.apply": { group: "core", annotations: { destructiveHint: false, idempotentHint: false } },
    "video.info": { group: "core" },
    "video.frame_at_time": { group: "core" },
    "video.time_of_frame": { group: "core" },
    "audio.info": { group: "core" },
    "files.list": { group: "core" },
    "files.read": { group: "core" },
    "files.write": { group: "core", annotations: { destructiveHint: true, idempotentHint: true } },
    "commands.run": {
        group: "core",
        name: "run_command",
        annotations: { destructiveHint: true, idempotentHint: false, openWorldHint: true },
    },
    "video.frame": {
        group: "typeset",
        description: "One video frame as a PNG image, with every Line, one Line or none drawn on it, cropped around " +
            "the ink unless full or crop is given. Image point (x, y) is video point " +
            "(crop.x + x * crop.width / width, crop.y + y * crop.height / height).",
        params: frameParams,
        outputSchema: {
            type: "object",
            properties: {
                frame: { type: "integer" },
                crop: { type: "object" },
                width: { type: "integer" },
                height: { type: "integer" },
            },
            required: ["frame", "crop", "width", "height"],
        },
    },
    "video.ink_bounds": { group: "typeset" },
    "video.colours": { group: "typeset" },
    "video.keyframes": { group: "typeset" },
    "video.set_keyframes": { group: "typeset", annotations: { destructiveHint: false, idempotentHint: true } },
    "typeset.perspective": { group: "typeset" },
    "typeset.clip": { group: "typeset" },
    "typeset.drawing": { group: "typeset" },
    "typeset.shift": { group: "typeset" },
    "typeset.hydra": { group: "typeset" },
    "typeset.check": { group: "typeset" },
    "typeset.apply": { group: "typeset", annotations: { destructiveHint: false, idempotentHint: false } },
    "audio.peaks": { group: "karaoke" },
    "karaoke.syllables": { group: "karaoke" },
    "karaoke.split": { group: "karaoke" },
    "karaoke.time": { group: "karaoke" },
    "karaoke.onsets": { group: "karaoke" },
    "karaoke.snap": { group: "karaoke" },
    "karaoke.kanji": { group: "karaoke" },
    "karaoke.furigana": { group: "karaoke" },
    "karaoke.check": { group: "karaoke" },
    "karaoke.template_preview": { group: "karaoke" },
    "karaoke.apply_template": { group: "karaoke", annotations: { destructiveHint: false, idempotentHint: false } },
    "karaoke.align": { group: "karaoke", annotations: { destructiveHint: false, idempotentHint: false } },
    "automation.run": {
        group: "automation",
        description: "Runs a Lua Automation script you write, as one macro on the active tab's selection, after the " +
            "user reads and approves it; every run asks again. Write a complete script: script_name, then " +
            "aegisub.register_macro(name, description, fn(subs, sel, active)), changing Lines through subs. " +
            "DependencyControl modules may be required. Prefer document_apply when no Lua is needed.",
        annotations: { destructiveHint: true, idempotentHint: false, openWorldHint: true },
    },
    "automation.macros": { group: "automation" },
    "translation.project": { group: "translate" },
    "nodes.catalogue": { group: "effects" },
    "nodes.validate": { group: "effects" },
    "effects.graphs": { group: "effects" },
    "effects.graph": { group: "effects" },
    "effects.edit": {
        group: "effects",
        description: "Edits a node-effect graph in steps and answers the new graph with its problems; the Document " +
            "doesn't change. Build from an empty graph with nodes from nodes_catalogue, check it with " +
            "effects_preview, then write it with effects_save and effects_apply.",
    },
    "effects.preview": { group: "effects" },
    "effects.save": { group: "effects", annotations: { destructiveHint: false, idempotentHint: true } },
    "effects.apply": { group: "effects", annotations: { destructiveHint: false, idempotentHint: false } },
    "plugins.list": { group: "plugins" },
    "formats.list": { group: "plugins" },
    "plugins.manifest": { group: "plugins" },
    "plugins.review": { group: "plugins", params: grantedPackageParams },
    "plugins.install": {
        group: "plugins",
        params: grantedPackageParams,
        description: "Asks the user to install a .hikariplugin they granted; " +
            "every install asks, in every mode. A declined install answers what the user said.",
        annotations: { destructiveHint: false, idempotentHint: true },
    },
    "plugins.run": { group: "plugins", annotations: { destructiveHint: true, idempotentHint: false, openWorldHint: true } },
    "vcs.status": { group: "git" },
    "vcs.diff": { group: "git" },
    "vcs.log": { group: "git" },
    "vcs.line_history": { group: "git" },
    "vcs.stage": { group: "git", annotations: { destructiveHint: true, idempotentHint: true } },
    "vcs.unstage": { group: "git", annotations: { destructiveHint: false, idempotentHint: true } },
    "vcs.discard": { group: "git", annotations: { destructiveHint: true, idempotentHint: true } },
    "vcs.commit": {
        group: "git",
        params: commitParams,
        annotations: { destructiveHint: true, idempotentHint: false },
    },
    "vcs.branch_create": { group: "git", annotations: { destructiveHint: false, idempotentHint: false } },
    "vcs.switch": { group: "git", annotations: { destructiveHint: false, idempotentHint: true } },
    "vcs.stash_push": { group: "git", annotations: { destructiveHint: false, idempotentHint: false } },
    "vcs.stash_apply": { group: "git", annotations: { destructiveHint: false, idempotentHint: false } },
    "vcs.fetch": { group: "git", annotations: { destructiveHint: false, idempotentHint: true, openWorldHint: true } },
    "vcs.pull": { group: "git", annotations: { destructiveHint: false, idempotentHint: false, openWorldHint: true } },
    "vcs.push": { group: "git", annotations: { destructiveHint: true, idempotentHint: false, openWorldHint: true } },
    "hosts.pull_requests": { group: "git", annotations: { openWorldHint: true } },
    "hosts.pull_request": { group: "git", annotations: { openWorldHint: true } },
    "hosts.pull_request_create": { group: "git", annotations: { destructiveHint: false, idempotentHint: false, openWorldHint: true } },
    "problems.list": { group: "app" },
    "problems.fix": { group: "app", annotations: { destructiveHint: false, idempotentHint: false } },
    "panels.list": { group: "app" },
    "panels.open": { group: "app", annotations: { destructiveHint: false, idempotentHint: true } },
    "panels.close": { group: "app", annotations: { destructiveHint: false, idempotentHint: true } },
    "panels.focus": { group: "app", annotations: { destructiveHint: false, idempotentHint: true } },
    "settings.list": { group: "app" },
    "settings.get": { group: "app" },
    "settings.set": { group: "app", annotations: { destructiveHint: false, idempotentHint: true } },
    "settings.open": { group: "app", annotations: { destructiveHint: false, idempotentHint: true } },
    "fonts.list": { group: "fonts" },
    "fonts.audit": { group: "fonts" },
    "fonts.check_coverage": { group: "fonts" },
    "fonts.search": { group: "fonts" },
    "fonts.collect": { group: "fonts", annotations: { destructiveHint: true, idempotentHint: true } },
    "fonts.attach": { group: "fonts", annotations: { destructiveHint: true, idempotentHint: true } },
    "media.inspect": { group: "media" },
    "media.extract_audio": {
        group: "media",
        outputSchema: {
            type: "object",
            properties: {
                clipId: { type: "string" },
                uri: { type: "string" },
                mimeType: { type: "string" },
                durationMs: { type: "integer" },
                bytes: { type: "integer" },
                format: { enum: ["wav", "mp3", "opus"] },
            },
            required: ["clipId", "uri", "mimeType", "durationMs", "bytes", "format"],
        },
    },
    "mux.plan": { group: "media" },
    "mux.cut": { group: "media", annotations: { destructiveHint: false, idempotentHint: false } },
    "mux.run": { group: "media", annotations: { destructiveHint: false, idempotentHint: false } },
    "media.burn_clip": { group: "media" },
    "audio.silence_segments": { group: "timing" },
    "timing.snap_to_keyframes": { group: "timing", annotations: { destructiveHint: false, idempotentHint: true } },
    "timing.fix_overlaps": { group: "timing", annotations: { destructiveHint: false, idempotentHint: true } },
    "timing.apply_lead": { group: "timing", annotations: { destructiveHint: false, idempotentHint: false } },
    "align.run": { group: "timing", annotations: { destructiveHint: false, idempotentHint: false } },
    "qc.audit": { group: "qc" },
    "spelling.check": { group: "qc" },
    "grammar.check": { group: "qc" },
    "japanese.tokenize": { group: "qc" },
    "document.compare": { group: "qc" },
    "visual.sample_frame_color": { group: "visual" },
    "visual.measure_text_bbox": { group: "visual" },
    "visual.solve_perspective": { group: "visual" },
    "motion.inspect": { group: "visual" },
    "motion.apply_tracking": { group: "visual", annotations: { destructiveHint: false, idempotentHint: false } },
    "node.trace_image": { group: "visual", annotations: { destructiveHint: false, idempotentHint: false } },
    "project.status": { group: "workspace" },
    "project.list_files": { group: "workspace" },
    "project.open_document": { group: "workspace", annotations: { destructiveHint: false, idempotentHint: true } },
    "document.resample": { group: "workspace", annotations: { destructiveHint: false, idempotentHint: false } },
    "document.export": { group: "workspace", annotations: { destructiveHint: true, idempotentHint: true } },
    "document.reload": { group: "workspace", annotations: { destructiveHint: false, idempotentHint: true } },
};

/**
 * Operations no tool offers as they are: search_commands wraps commands.list, read_skill the skills, the sidecar
 * knows the version, project.info answers for the window the user works in, not the thread's, and only a
 * translation run Qt approved writes the project files. video.frames answers raw pixel batches no model reads;
 * video.frame gives images. plugins.scaffold answers unavailable. The plugin-only operations refuse every other caller.
 */
const kUnoffered: readonly OperationName[] = ["commands.list", "skills.list", "skills.read", "api.version", "project.info",
    "hss.inspect", "media.active",
    "translation.project_write", "video.frames", "automation.run_macro", "vcs.refs", "vcs.show", "marks.set",
    "marks.clear", "marks.list", "presence.set_text", "document.group_begin", "document.group_end", "programs.run",
    "programs.start", "programs.send", "programs.stop", "problems.set", "problems.clear",
    "status_items.set", "plugins.scaffold", "vcs.repositories", "vcs.stashes", "vcs.remotes", "vcs.branch_delete",
    "vcs.stash_drop", "vcs.init", "vcs.clone", "vcs.merge_resolve", "hosts.instances", "hosts.comment",
    "hosts.review_submit", "hosts.thread_resolve", "hosts.merge", "hosts.checks", "hosts.checks_rerun",
    "clips.list", "clips.read"];

export interface Entry {
    tool: Tool;
    group: Group;
    /** Absent for the tools the sidecar answers itself. */
    operation?: OperationName;
}

interface Operation {
    name: OperationName;
    access: "read" | "write";
    summary: string;
    deprecatedIn?: number;
    params: JsonSchema;
    result?: JsonSchema;
}

/** HA1's reference, as `api.json` holds it or the app sends it in `initialize`. */
export interface Reference {
    version?: number;
    $defs: Record<string, JsonSchema>;
    operations: Operation[];
}

export const kOwnReference = reference as unknown as Reference;

export function compactOutputSchema(schema: JsonSchema): JsonSchema {
    const properties = (schema.properties ?? {}) as Record<string, JsonSchema>;
    const compactProperties: Record<string, JsonSchema> = {};
    for (const [key, prop] of Object.entries(properties)) {
        if (Array.isArray(prop.enum))
            compactProperties[key] = { enum: prop.enum };
        else if (prop.type !== undefined)
            compactProperties[key] = { type: prop.type };
        else
            compactProperties[key] = {};
    }
    const out: JsonSchema = { type: "object", properties: compactProperties };
    if (Array.isArray(schema.required) && schema.required.length > 0)
        out.required = schema.required;
    return out;
}

function entry(name: string, description: string, inputSchema: JsonSchema, access: "read" | "write", group: Group,
    operation?: OperationName, options?: ToolOptions): Entry {
    return { tool: tool(name, description, inputSchema, access, group, options), group, operation };
}

export interface ExtraGroup {
    group: string;
    description: string;
}

/** The tools one app offers: an operation that app's reference lacks is never offered. */
export class Catalogue {
    readonly entries: readonly Entry[];
    private readonly operations: Map<string, Operation>;
    private readonly toolNames: Map<string, string>;

    constructor(private readonly reference: Reference) {
        this.operations = new Map(reference.operations.map((op) => [op.name, op]));
        this.toolNames = new Map<string, string>([
            ...reference.operations.flatMap((op): [string, string][] => {
                const placement = kPlacements[op.name];
                return placement ? [[op.name, placement.name ?? op.name.replaceAll(".", "_")]] : [];
            }),
            ["commands.list", "search_commands"],
        ]);
        this.entries = this.build();
    }

    /** HA1's text with each operation it names given as the tool that offers it. */
    forModel(text: string): string {
        return text.replace(/\b[a-z]+(?:\.[a-z_]+)+\b/g, (name) => this.toolNames.get(name) ?? name);
    }

    /** HA1's operations that no tool offers and that aren't meant to be left out. */
    unplacedOperations(): string[] {
        return [...this.operations.keys()].filter((name) =>
            !kPlacements[name as OperationName] && !kUnoffered.includes(name as OperationName));
    }

    private schema(params: JsonSchema): JsonSchema {
        const inlined = inline(params, this.reference.$defs, (text) => this.forModel(text));
        return inlined.properties ? inlined : { ...inlined, properties: {} };
    }

    private outputSchema(op: Operation, placement: Placement): JsonSchema | undefined {
        if (placement.outputSchema)
            return placement.outputSchema;
        if (!op.result)
            return undefined;
        return compactOutputSchema(this.schema(op.result));
    }

    private searchable(): Group[] {
        return (Object.keys(kGroups) as Group[]).filter((group) => group !== "core" &&
            [...this.operations.keys()].some((name) => kPlacements[name as OperationName]?.group === group));
    }

    /** search_tools, listing the catalogue's searchable groups and then `extra`. */
    searchToolsTool(extra: readonly ExtraGroup[] = []): Tool {
        const all = [...this.searchable().map((group) => ({ group, description: kGroups[group] as string })), ...extra];
        const groups = all.map(({ group, description }) => `${group} (${description})`).join("; ");
        return tool("search_tools",
            `Finds more tools by words or by group and offers them from then on. Groups: ${groups}.`,
            {
                type: "object",
                properties: {
                    query: { type: "string", minLength: 1, description: "Words to look for, such as \"video frame\"." },
                    group: { enum: all.map((g) => g.group), description: "Every tool of one group." },
                },
                additionalProperties: false,
            }, "read", "core", {
                outputSchema: {
                    type: "object",
                    properties: {
                        tools: { type: "array" },
                        alreadyOffered: { type: "array" },
                    },
                    required: ["tools"],
                },
            });
    }

    private searchTools(): Entry {
        return { tool: this.searchToolsTool(), group: "core" };
    }

    private searchCommands(list: Operation): Entry {
        const window = (list.params.properties as Record<string, JsonSchema>).window!;
        return entry("search_commands",
            "Finds HikariSub's commands, the actions of menus, toolbars and shortcuts, by words in their id or name, with " +
            "whether each is enabled now and its keys. run_command runs one.",
            {
                type: "object",
                properties: {
                    query: { type: "string", minLength: 1, description: "Words to look for, such as \"save subtitles\"." },
                    window,
                    limit: { type: "integer", minimum: 1, maximum: 100, description: "20 when omitted." },
                },
                required: ["query"],
                additionalProperties: false,
            }, list.access, "core", "commands.list", {
                outputSchema: {
                    type: "object",
                    properties: {
                        commands: { type: "array" },
                        total: { type: "integer" },
                    },
                    required: ["commands", "total"],
                },
            });
    }

    private build(): Entry[] {
        const entries: Entry[] = [this.searchTools(), { tool: kDocumentScriptTool, group: "core" }];
        const list = this.operations.get("commands.list");
        if (list)
            entries.push(this.searchCommands(list));
        for (const op of this.reference.operations) {
            const placement = kPlacements[op.name];
            if (placement && op.deprecatedIn === undefined)
                entries.push(entry(this.toolNames.get(op.name)!, placement.description ?? this.forModel(op.summary),
                    (placement.params ?? ((schema) => schema))(this.schema(op.params)), op.access, placement.group, op.name, {
                        outputSchema: this.outputSchema(op, placement),
                        annotations: placement.annotations,
                    }));
        }
        return entries;
    }
}

export const kCatalogue = new Catalogue(kOwnReference);
