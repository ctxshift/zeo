import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { mkdirSync, readFileSync, readdirSync, realpathSync, writeFileSync } from "node:fs";
import { constants } from "node:os";
import { basename, dirname, join, resolve } from "node:path";
import { parseArgs } from "node:util";

export const windows = process.platform === "win32";

type Option = { required?: boolean; default?: string; choices?: readonly string[]; help?: string } | { flag: true; help?: string };

export class UsageError extends Error {}

export async function cli<const Options extends Record<string, Option>>(
    name: string,
    description: string,
    args: string[],
    options: Options,
    run: (values: { [Key in keyof Options]: Options[Key] extends { flag: true } ? boolean : string }) => void | Promise<void>,
): Promise<number> {
    const entries = Object.entries(options);
    const parameters = entries.map(([key, option]) => {
        const flag = "flag" in option ? `--${key}` : `--${key} ${option.choices?.join("|") ?? key.toUpperCase()}`;
        return "required" in option && option.required ? flag : `[${flag}]`;
    });
    const usage = `usage: ${name} [-h] ${parameters.join(" ")}`;
    try {
        const values: Record<string, string | boolean | undefined> = parseArgs({
            args,
            options: {
                help: { type: "boolean", short: "h" },
                ...Object.fromEntries(entries.map(([key, option]) => [
                    key, { type: "flag" in option ? "boolean" : "string", default: "flag" in option ? false : option.default },
                ])),
            },
        }).values;
        if (values.help) {
            console.log([usage, "", description, ...entries.filter(([, option]) => option.help)
                .map(([key, option]) => `  --${key}  ${option.help}`)].join("\n"));
            return 0;
        }
        for (const [key, option] of entries) {
            if ("flag" in option) continue;
            const value = values[key];
            if (option.required && value === undefined) throw new UsageError(`the following argument is required: --${key}`);
            if (option.choices && !option.choices.includes(String(value))) {
                throw new UsageError(`invalid choice for --${key}: ${value} (choose from ${option.choices.join(", ")})`);
            }
        }
        await run(values as Parameters<typeof run>[0]);
        return 0;
    } catch (error) {
        const usageError = error instanceof UsageError ||
            (error instanceof Error && (error as NodeJS.ErrnoException).code?.startsWith("ERR_PARSE_ARGS"));
        if (usageError) console.error(usage);
        console.error(error instanceof Error ? error.message : String(error));
        return usageError ? 2 : 1;
    }
}

export function require(condition: unknown, message: string): asserts condition {
    if (!condition) throw new Error(message);
}

export function digest(path: string): string {
    return createHash("sha256").update(readFileSync(path)).digest("hex");
}

export function record(path: string, value: unknown): void {
    writeFileSync(path, JSON.stringify(value, null, 2) + "\n");
}

export function newDirectory(path: string): string {
    const absolute = resolve(path);
    mkdirSync(dirname(absolute), { recursive: true });
    const output = join(realpathSync(dirname(absolute)), basename(absolute));
    mkdirSync(output);
    return output;
}

export function inventory(root: string): Record<string, string | null> {
    const entries: [string, string | null][] = [];
    function walk(path: string, prefix: string) {
        for (const entry of readdirSync(path, { withFileTypes: true })) {
            const child = join(path, entry.name);
            const relative = join(prefix, entry.name);
            entries.push([relative, entry.isDirectory() ? null : digest(child)]);
            if (entry.isDirectory()) walk(child, relative);
        }
    }
    walk(root, "");
    return Object.fromEntries(entries);
}

export function command(
    [program, ...args]: string[],
    cwd: string,
    timeout: number,
    env?: NodeJS.ProcessEnv,
) {
    return spawnSync(program, args, {
        cwd, env, timeout: timeout * 1000, killSignal: "SIGKILL", maxBuffer: 64 * 1024 * 1024, windowsHide: true,
    });
}

export function exitCode(status: number | null, signal: NodeJS.Signals | null): number | null {
    return signal ? -constants.signals[signal] : status;
}

export function text(data: Buffer): string {
    return data.toString("utf8").replace(/\r\n?/g, "\n");
}

export function lines(value: string): string[] {
    if (value === "") return [];
    return value.replace(/\n$/, "").split("\n");
}

export type Diagnostic = {
    severity: string;
    code: string;
    message: string;
    primary: {
        path: string;
        byte_start: number;
        byte_end: number;
        line: number;
        column: number;
        end_line: number;
        end_column: number;
    } | null;
};

export function singleDiagnostic(stderr: Buffer, step: string): Diagnostic {
    const { diagnostics } = JSON.parse(stderr.toString("utf8"));
    require(Array.isArray(diagnostics) && diagnostics.length === 1, `${step} must report exactly one diagnostic`);
    return diagnostics[0];
}
