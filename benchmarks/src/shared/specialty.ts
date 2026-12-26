import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { cpus, machine, release, type } from "node:os";
import { dirname, join } from "node:path";
import { command, integer, UsageError } from "./harness.ts";
import type { CommandResult } from "./harness.ts";

import { repositoryRoot as repo } from "./paths.ts";

export { repo };
export const windows = process.platform === "win32";
export const exeSuffix = windows ? ".exe" : "";
export const host = () => `${type()}-${release()}-${machine()}`;
export const cpu = () => cpus()[0]?.model ?? null;
export const textOption = { type: "string" } as const;
export const option = (value: number | string) => ({ ...textOption, default: String(value) });
export const outputOptions = { compiler: textOption, output: textOption, notes: textOption };

export function countOption(fallback: number, minimum = 1, maximum = Number.MAX_SAFE_INTEGER) {
    return { ...option(fallback), validate(value: string, name: string) {
        const count = integer(value);
        if (count < minimum || count > maximum) {
            throw new UsageError(`--${name} requires an integer between ${minimum} and ${maximum}`);
        }
    } };
}

export function durationOption(fallback: number) {
    return { ...option(fallback), validate(value: string, name: string) {
        const duration = Number(value);
        if (!Number.isFinite(duration) || duration <= 0) throw new UsageError(`--${name} must be positive and finite`);
    } };
}

export function choiceOption(choices: readonly string[], fallback?: string) {
    return { ...textOption, default: fallback, validate(value: string, name: string) {
        if (!choices.includes(value)) throw new UsageError(`--${name} requires ${choices.join(" or ")}`);
    } };
}

export function writeText(path: string, contents: string): void {
    mkdirSync(dirname(path), { recursive: true });
    writeFileSync(path, contents);
}

export async function scratch<T>(prefix: string, work: (directory: string) => Promise<T>): Promise<T> {
    const parent = join(repo, "target");
    mkdirSync(parent, { recursive: true });
    const directory = mkdtempSync(join(parent, prefix));
    try {
        return await work(directory);
    } finally {
        rmSync(directory, { recursive: true, force: true });
    }
}

export function requireExit<T extends CommandResult>(result: T, args: string[], expected = 0): T {
    if (result.launch_error || result.timeout || result.interrupted || result.exit !== expected) {
        const status = result.launch_error ?? (result.timeout ? "timed out" : result.interrupted ? "interrupted" : `exit ${result.exit}`);
        throw new Error(`${JSON.stringify(args)}: ${status}\nstdout: ${result.stdout}\nstderr: ${result.stderr}`);
    }
    return result;
}

export async function checked(args: string[], { cwd, env, timeout = 300, expected = 0 }: {
    cwd?: string; env?: NodeJS.ProcessEnv; timeout?: number; expected?: number;
} = {}): Promise<CommandResult> {
    return requireExit(await command(args, timeout, env, undefined, { cwd }), args, expected);
}

export type Timings = { kind: string; counts: Record<string, number>; total_seconds: number };

export function timings(stderr: string): Timings | undefined {
    for (const line of stderr.split(/\r?\n/)) {
        if (!line.startsWith('{"')) continue;
        try {
            const data = JSON.parse(line) as Timings;
            if (data.kind === "zeo.timings.v1") return data;
        } catch (error) {
            if (!(error instanceof SyntaxError)) throw error;
        }
    }
}

export async function logged(args: string[], log: string, timeout: number) {
    const result = await command(args, timeout);
    writeFileSync(log + ".out", result.stdout);
    writeFileSync(log + ".err", result.stderr);
    if (result.launch_error || result.timeout) requireExit(result, args);
    return { command: args, exit: result.exit, seconds: result.seconds,
        stdout: result.stdout, stderr: result.stderr.slice(-4000), timings: timings(result.stderr) };
}
