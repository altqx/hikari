import { RpcError } from "../rpc";
import type { Content } from "../tools/toolset";
import { McpError } from "./errors";

export interface PromptArgument {
    name: string;
    description?: string;
    required?: boolean;
}

export interface PromptSummary {
    name: string;
    title?: string;
    description: string;
    arguments?: PromptArgument[];
}

export interface PromptMessage {
    role: "user" | "assistant";
    content: Content;
}

export interface PromptDefinition extends PromptSummary {
    render(args: Record<string, string>): PromptMessage[];
}

export interface GetPromptResult {
    description: string;
    messages: PromptMessage[];
}

function isObject(value: unknown): value is Record<string, unknown> {
    return typeof value === "object" && value !== null && !Array.isArray(value);
}

const kDefaultPrompts: readonly PromptDefinition[] = [
    {
        name: "inspect-document",
        title: "Inspect Document",
        description: "Inspect an open subtitle Document's styles, timing range, line count, and potential issues.",
        arguments: [
            { name: "document", description: "Optional Document id (defaults to the active Document).", required: false },
        ],
        render(args) {
            const target = args.document ? `Document ${args.document}` : "the active Document";
            return [{
                role: "user",
                content: {
                    type: "text",
                    text: `Inspect ${target} in HikariSub. Use documents_list/documents_get, styles_list, info_list, and `
                        + "lines_list (or hikari://documents resources) to report its format, revision, line count, "
                        + "style summary, and any obvious timing or formatting issues.",
                },
            }];
        },
    },
    {
        name: "typeset-sign",
        title: "Typeset Onscreen Sign",
        description: "Match an onscreen sign step by step using video frames, typesetting solvers, and render checks.",
        arguments: [
            { name: "line", description: "Target Line id or timestamp to typeset.", required: false },
            { name: "notes", description: "Visual notes about the sign.", required: false },
        ],
        render(args) {
            const target = args.line ? ` for ${args.line}` : "";
            const notes = args.notes ? ` Notes: ${args.notes}` : "";
            return [{
                role: "user",
                content: {
                    type: "text",
                    text: `Typeset the onscreen sign${target} in HikariSub.${notes} Activate the typeset tool group `
                        + "via search_tools, inspect the frame with video_frame and video_colours, compute tags with "
                        + "the deterministic typeset_* solvers, verify with typeset_check and video_frame, and apply "
                        + "only verified edits.",
                },
            }];
        },
    },
    {
        name: "qc-scene",
        title: "QC Scene",
        description: "Audit a subtitle scene for timing overlaps, reading speed, missing styles, and visual collisions.",
        arguments: [
            { name: "start", description: "Optional start timestamp (e.g. 0:01:00.00).", required: false },
            { name: "end", description: "Optional end timestamp (e.g. 0:02:00.00).", required: false },
        ],
        render(args) {
            const span = args.start || args.end
                ? ` from ${args.start ?? "start"} to ${args.end ?? "end"}`
                : " in the current selection or active Document";
            return [{
                role: "user",
                content: {
                    type: "text",
                    text: `Run a subtitle QC pass${span}. Read lines with lines_find/lines_list, check styles with `
                        + "styles_list, and activate app/typeset tools via search_tools as needed to report overlaps, "
                        + "high CPS, style mismatches, and visual collisions with exact Line ids.",
                },
            }];
        },
    },
    {
        name: "translate-lines",
        title: "Translate Lines",
        description: "Translate subtitle lines while preserving ASS override tags, glossary terms, and character voice.",
        arguments: [
            { name: "language", description: "Target language (e.g. English, Japanese).", required: true },
            { name: "document", description: "Optional Document id (defaults to the active Document).", required: false },
        ],
        render(args) {
            const target = args.document ? `Document ${args.document}` : "the active Document";
            return [{
                role: "user",
                content: {
                    type: "text",
                    text: `Translate lines in ${target} into ${args.language}. First inspect translation project `
                        + "references (activate the translate group via search_tools and call translation_project) and "
                        + "read surrounding context with lines_list. Preserve all ASS override tags and apply edits "
                        + "through document_apply against the current revision.",
                },
            }];
        },
    },
    {
        name: "episode-swarm",
        title: "Episode Production Swarm",
        description: "Orchestrate a full-episode $swarm across Honya translation, TLC, typesetting, karaoke, burned-clip QC, and MKV mux.",
        arguments: [
            { name: "episode", description: "Episode label (e.g. Episode 04).", required: false },
            { name: "language", description: "Target language (e.g. English).", required: false },
            { name: "document", description: "Optional Document id (defaults to the active Document).", required: false },
        ],
        render(args) {
            const episode = args.episode ? ` for ${args.episode}` : "";
            const language = args.language ? ` into ${args.language}` : "";
            const target = args.document ? ` on Document ${args.document}` : "";
            return [{
                role: "user",
                content: {
                    type: "text",
                    text: `Run the bundled episode-swarm playbook${episode}${language}${target}. First read `
                        + "skill://episode-swarm/SKILL.md (or read_skill \"episode-swarm\") and inspect "
                        + "hikari://media/active, hikari://fonts/active, and lines_list. Initialize the swarm plan "
                        + "(Translation, TLC, Typesetting, Timing, QC, Mux), lock Honya glossary/characters via "
                        + "glossary-bible, dispatch disjoint sharded honya-translator-* and typesetter-* workers, "
                        + "run read-only qc-verifier with video_frame/media_burn_clip posting Screenshot:/Clip: "
                        + "artifacts to #qa, and finish with muxer font audit and mux_plan.",
                },
            }];
        },
    },
];

/** Curated MCP prompt templates offered via `prompts/list` and `prompts/get`. */
export class Prompts {
    private readonly byName = new Map<string, PromptDefinition>();

    constructor(extra: readonly PromptDefinition[] = []) {
        for (const prompt of [...kDefaultPrompts, ...extra])
            this.byName.set(prompt.name, prompt);
    }

    register(prompt: PromptDefinition): void {
        this.byName.set(prompt.name, prompt);
    }

    list(): { prompts: PromptSummary[] } {
        return {
            prompts: [...this.byName.values()].map(({ name, title, description, arguments: args }) => ({
                name,
                ...(title ? { title } : {}),
                description,
                ...(args && args.length > 0 ? { arguments: args } : {}),
            })),
        };
    }

    get(name: string, rawArgs?: unknown): GetPromptResult {
        const prompt = this.byName.get(name);
        if (!prompt)
            throw new RpcError(McpError.invalidParams, `Unknown prompt: ${name}`);
        if (rawArgs !== undefined && !isObject(rawArgs))
            throw new RpcError(McpError.invalidParams, "prompts/get arguments must be an object of strings");
        const args: Record<string, string> = {};
        if (rawArgs) {
            for (const [key, value] of Object.entries(rawArgs)) {
                if (typeof value !== "string")
                    throw new RpcError(McpError.invalidParams, `Prompt argument "${key}" must be a string`);
                args[key] = value;
            }
        }
        for (const arg of prompt.arguments ?? []) {
            if (arg.required && (!args[arg.name] || args[arg.name]!.trim().length === 0))
                throw new RpcError(McpError.invalidParams, `Prompt "${name}" requires argument "${arg.name}"`);
        }
        return {
            description: prompt.description,
            messages: prompt.render(args),
        };
    }
}
