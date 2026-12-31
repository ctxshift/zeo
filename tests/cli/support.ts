import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";

export const root = resolve(import.meta.dirname, "../..");

export const commandNames = [
    "init", "check", "map", "show", "lint", "fmt", "test", "run", "serve", "guide",
    "explain", "env", "setup", "doctor", "component", "build", "emit-c", "verify", "lock", "fetch",
];

export function lines(text: string): string[] {
    return text === "" ? [] : text.replace(/\r?\n$/, "").split(/\r?\n/);
}

export function commandRows(text: string): string[] {
    const rows = lines(text);
    const heading = rows.indexOf("Commands:");
    assert.ok(heading >= 0, text);
    const end = rows.findIndex((line, index) => index > heading && !line.startsWith("  "));
    return rows.slice(heading + 1, end < 0 ? undefined : end);
}

type CommandOptions = { cwd?: string; env?: Record<string, string> };
export type Output = { command: string; status: number; stdout: string; stderr: string };

export type Context = ReturnType<typeof testContext>;
export type Suite = Record<string, ((context: Context) => void) | string>;

export function testContext(compiler: string, lsp: string, cwd: string, deadline: number, {
    env: baseEnv = process.env, commandTimeout = 30_000,
}: { env?: NodeJS.ProcessEnv; commandTimeout?: number } = {}) {
    function execute(executable: string, args: string[], options: CommandOptions = {}): Output {
        const command = JSON.stringify([executable, ...args]);
        const env = { ...baseEnv };
        const overrides = { ZEO_OUTPUT: undefined, ...options.env };
        for (const key of Object.keys(env)) {
            // Windows environment keys are case-insensitive.
            if (Object.hasOwn(overrides, process.platform === "win32" ? key.toUpperCase() : key)) delete env[key];
        }
        Object.assign(env, overrides);
        const remaining = Math.floor(deadline - performance.now());
        assert.ok(remaining > 0, `case deadline reached before ${command}`);
        const result = spawnSync(executable, args, {
            cwd: options.cwd ?? cwd, env, timeout: Math.min(commandTimeout, remaining),
            killSignal: "SIGKILL", maxBuffer: 4 * 1024 * 1024, windowsHide: true,
        });
        const stdout = result.stdout?.toString() ?? "";
        const stderr = result.stderr?.toString() ?? "";
        assert.ok(!result.error && result.signal === null && result.status !== null,
            `${command}\n${result.error ?? result.signal}\nstdout: ${stdout}\nstderr: ${stderr}`);
        const utf8 = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true });
        return { command, status: result.status, stdout: utf8.decode(result.stdout), stderr: utf8.decode(result.stderr) };
    }

    return {
        cwd,
        path: (relative: string) => join(cwd, relative),
        write(relative: string, source: string) {
            const destination = join(cwd, relative);
            mkdirSync(dirname(destination), { recursive: true });
            writeFileSync(destination, source);
        },
        zeo: (args: string[], options?: CommandOptions) => execute(compiler, args, options),
        lsp: (args: string[], options?: CommandOptions) => execute(lsp, args, options),
        exec: execute,
    };
}

export function describe(output: Output): string {
    return `${output.command}\nexit ${output.status}\nstdout: ${output.stdout}\nstderr: ${output.stderr}`;
}

export function success(output: Output): string {
    assert.equal(output.status, 0, describe(output));
    assert.equal(output.stderr, "", describe(output));
    return output.stdout;
}

export function failure(output: Output, status = 1): string {
    assert.equal(output.status, status, describe(output));
    assert.equal(output.stdout, "", describe(output));
    return output.stderr;
}

export function includes(text: string, expected: string, context = ""): void {
    assert.ok(text.includes(expected), `${context}\nexpected ${JSON.stringify(expected)} in:\n${text}`);
}

export function excludes(text: string, unexpected: string): void {
    assert.ok(!text.includes(unexpected), `unexpected ${JSON.stringify(unexpected)} in:\n${text}`);
}

export function report<T extends object>(output: Output): T {
    const result = JSON.parse(success(output));
    assert.equal(result.schema_version, 1, describe(output));
    return result;
}

export function array(value: unknown): unknown[] {
    assert.ok(Array.isArray(value), `expected an array, got ${JSON.stringify(value)}`);
    return value;
}

export function findRow<T extends object>(rows: T[], field: keyof T, expected: string): T {
    assert.ok(Array.isArray(rows), `expected rows, got ${JSON.stringify(rows)}`);
    const row = rows.find(entry => entry[field] === expected);
    assert.ok(row, `missing ${String(field)}=${expected} in ${JSON.stringify(rows)}`);
    return row;
}

export function checkedIn(relative: string): string {
    return readFileSync(join(root, relative), "utf8").replaceAll("\r\n", "\n");
}

export function writeInspectionPackage(context: Context, app: string, adapter: string): void {
    context.write("package.toml", `
manifest-version = 1
[package]
name = "inspection"
version = "0.1.0"
source-root = "src"
[targets.app]
kind = "executable"
root-module = "app"
[targets.clean]
kind = "executable"
root-module = "clean"
`);
    context.write("src/app/main.zeo", app);
    context.write("src/clean/main.zeo", "fn main() -> i32 { return 0; }\n");
    context.write("src/host/adapter/adapter.zeo", adapter);
}
