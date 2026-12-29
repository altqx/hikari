import { kProtocolVersion } from "../src/protocol";

export async function initialize(command: string[], params: object): Promise<{ text: string; elapsedMs: number }> {
    const request = JSON.stringify({ jsonrpc: "2.0", id: 1, method: "initialize",
        params: { protocolVersion: kProtocolVersion, ...params } }) + "\n";
    const began = performance.now();
    const child = Bun.spawn(command, { stdin: "pipe", stdout: "pipe", stderr: "inherit", env: { PATH: process.env.PATH ?? "" } });
    child.stdin.write(request);
    child.stdin.flush();
    const reader = child.stdout.getReader();
    let text = "";
    while (!text.includes("\n")) {
        const { value, done } = await reader.read();
        if (done)
            break;
        text += new TextDecoder().decode(value);
    }
    const elapsedMs = performance.now() - began;
    child.stdin.end();
    await child.exited;
    return { text, elapsedMs };
}
