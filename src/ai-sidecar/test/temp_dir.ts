import { rmSync } from "node:fs";

const kRetried = new Set(["EBUSY", "EMFILE", "ENFILE", "ENOTEMPTY", "EPERM"]);
const kAttempts = 20;
const kDelayMs = 250;

// Bun 1.4.4's rmSync parses maxRetries and retryDelay but ignores them, and on Windows a
// child we spawned or a virus scanner can briefly hold a handle on a file inside the dir.
export function removeTempDir(dir: string) {
    for (let attempt = 1; ; ++attempt) {
        try {
            rmSync(dir, { recursive: true, force: true });
            return;
        } catch (error) {
            if (attempt >= kAttempts || !kRetried.has((error as NodeJS.ErrnoException).code ?? ""))
                throw error;
            Bun.sleepSync(kDelayMs);
        }
    }
}
