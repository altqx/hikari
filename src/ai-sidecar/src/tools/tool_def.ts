import type { JsonSchema } from "./schema";

export interface ToolAnnotations {
    title?: string;
    readOnlyHint: boolean;
    destructiveHint: boolean;
    idempotentHint: boolean;
    openWorldHint: boolean;
}

/** MCP's Tool, as `tools/list` gives it. */
export interface Tool {
    name: string;
    description: string;
    inputSchema: JsonSchema;
    outputSchema?: JsonSchema;
    annotations: ToolAnnotations;
    /** A catalogue group, or a ToolSource's. */
    _meta: { "hikari/group": string };
}

export interface ToolOptions {
    outputSchema?: JsonSchema;
    annotations?: Partial<Omit<ToolAnnotations, "readOnlyHint">>;
}

export function defaultAnnotations(access: "read" | "write",
    overrides?: Partial<Omit<ToolAnnotations, "readOnlyHint">>): ToolAnnotations {
    const readOnlyHint = access === "read";
    return {
        ...(overrides?.title ? { title: overrides.title } : {}),
        readOnlyHint,
        destructiveHint: overrides?.destructiveHint ?? !readOnlyHint,
        idempotentHint: overrides?.idempotentHint ?? readOnlyHint,
        openWorldHint: overrides?.openWorldHint ?? false,
    };
}

export function tool(name: string, description: string, inputSchema: JsonSchema, access: "read" | "write",
    group: string, options?: ToolOptions): Tool {
    return {
        name,
        description,
        inputSchema,
        ...(options?.outputSchema ? { outputSchema: options.outputSchema } : {}),
        annotations: defaultAnnotations(access, options?.annotations),
        _meta: { "hikari/group": group },
    };
}
