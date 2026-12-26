import { spawn } from "node:child_process";
import { get } from "node:http";
import { benchmarkSignal, maxBuffer, terminateChild } from "./harness.ts";

export function liveProcess(args: string[], { cwd, env }: { cwd?: string; env?: NodeJS.ProcessEnv } = {}) {
    const signal = benchmarkSignal();
    signal?.throwIfAborted();
    const child = spawn(args[0], args.slice(1), {
        cwd, env, stdio: ["pipe", "pipe", "pipe"], windowsHide: true, detached: process.platform !== "win32",
    });
    const stdout: Buffer[] = [], stderr: Buffer[] = [];
    let bytes = 0, error: Error | undefined, done = false;
    const kill = () => { if (!done) terminateChild(child); };
    const capture = (chunks: Buffer[]) => (chunk: Buffer) => {
        bytes += chunk.length;
        if (bytes <= maxBuffer) chunks.push(chunk);
        else if (!error) {
            error = new Error(`command output exceeded ${maxBuffer} bytes`);
            kill();
        }
    };
    // Drain both pipes even when a caller also consumes a stream for protocol messages.
    child.stdout.on("data", capture(stdout));
    child.stderr.on("data", capture(stderr));
    child.on("error", failure => { error ??= failure; });
    child.stdin.on("error", failure => { error ??= failure; });
    signal?.addEventListener("abort", kill, { once: true });
    const closed = new Promise<number | null>(resolve => child.once("close", code => {
        done = true;
        signal?.removeEventListener("abort", kill);
        resolve(code);
    }));
    return {
        child, closed, kill,
        status: () => ({ done, error, stdout: Buffer.concat(stdout).toString(), stderr: Buffer.concat(stderr).toString() }),
        async wait(milliseconds: number) {
            const exit = await deadline(closed, milliseconds, `${args[0]} did not exit`);
            signal?.throwIfAborted();
            if (error) throw error;
            return { exit, stdout: Buffer.concat(stdout).toString(), stderr: Buffer.concat(stderr).toString() };
        },
    };
}

export async function deadline<T>(promise: Promise<T>, milliseconds: number, message: string): Promise<T> {
    let timer: NodeJS.Timeout | undefined;
    try {
        return await Promise.race([promise, new Promise<never>((_, reject) => {
            timer = setTimeout(() => reject(new Error(message)), Math.max(0, milliseconds));
        })]);
    } finally {
        clearTimeout(timer);
    }
}

export function httpProbe(port: number, path: string, expected: Buffer, timeout = 5000): Promise<void> {
    return new Promise((resolve, reject) => {
        const request = get({ host: "127.0.0.1", port, path, agent: false }, response => {
            const body = Buffer.alloc(expected.length);
            let offset = 0;
            response.on("data", (chunk: Buffer) => {
                if (!chunk.equals(expected.subarray(offset, offset + chunk.length))) {
                    const error = new Error("unexpected HTTP response body");
                    reject(error);
                    request.destroy(error);
                    return;
                }
                chunk.copy(body, offset);
                offset += chunk.length;
            });
            response.on("error", reject);
            response.on("end", () => {
                if (response.statusCode !== 200 || offset !== body.length || !body.equals(expected)) {
                    reject(new Error("unexpected HTTP response"));
                } else resolve();
            });
        });
        const timer = setTimeout(() => request.destroy(new Error("HTTP probe timed out")), timeout);
        request.on("error", reject);
        request.on("close", () => clearTimeout(timer));
    });
}
