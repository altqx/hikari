import { parseArgs } from "node:util";
import { initialize } from "./initialize";

const { values } = parseArgs({
    options: {
        runtime: { type: "string" },
        bundle: { type: "string" },
        single: { type: "string" },
        runs: { type: "string", default: "20" },
    },
});
const { runtime, bundle, single } = values;
if (!runtime || !bundle || !single) {
    console.error("usage: bun tools/startup.ts --runtime <hikari-ai-runtime> --bundle <hikari-ai.js> " +
        "--single <hikari-ai-single> [--runs n]");
    process.exit(64);
}
const runs = Number(values.runs);

async function msToInitialize(command: string[]): Promise<number> {
    const { text, elapsedMs } = await initialize(command, { hikariApiVersion: 1, buildId: "startup" });
    if (JSON.parse(text).id !== 1)
        throw new Error(`${command.join(" ")} didn't answer initialize: ${text}`);
    return elapsedMs;
}

async function median(command: string[]): Promise<number> {
    await msToInitialize(command);
    const times: number[] = [];
    for (let i = 0; i < runs; ++i)
        times.push(await msToInitialize(command));
    times.sort((a, b) => a - b);
    return times[Math.floor(runs / 2)]!;
}

const whole = await median([single]);
const split = await median([runtime, bundle]);
const limit = whole * 1.1 + 20;
console.log(`single file ${whole.toFixed(1)} ms, runtime and bundle ${split.toFixed(1)} ms, limit ${limit.toFixed(1)} ms`);
if (split > limit) {
    console.error("the split sidecar starts slower than the single file allows");
    process.exit(1);
}
