import assert from "node:assert/strict";
import { execFile, spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import { basename, dirname, extname, join } from "node:path";
import { promisify } from "node:util";
import { describe, lines, root, type Output } from "../cli/support.ts";

export { root };
export const windows = process.platform === "win32";
export const macos = process.platform === "darwin";
export const exeSuffix = windows ? ".exe" : "";

export type Context = {
    compiler: string;
    cwd: string;
    path(relative: string): string;
    executable(): string;
    zeo(args: string[], options?: CommandOptions): Output;
    zeoAsync(args: string[]): Promise<Output>;
    execute(executable: string, args: string[], options?: CommandOptions): Output;
    writeFile(relative: string, contents: string | Buffer): string;
    workspace(prefix: string): Context;
    source(contents: string): string;
    build(source: string, output: string, kind: string, inputs: string[]): Output;
    buildProgram(source: string): Output;
    emit(contents: string): Output;
    native(sources: string[], optimized: boolean): string;
};
export type Suite = Record<string, (work: Context) => void | Promise<void>>;
export type { Output };

const execFileAsync = promisify(execFile);

export class UnavailableCase extends Error {}

export function timingCounts(output: Output): Record<string, number> {
    success(output);
    const timing = lines(output.stderr).find(line => line.includes('"kind":"zeo.timings.v1"'));
    assert.ok(timing, describe(output));
    return JSON.parse(timing).counts;
}

export function writeSource(path: string, source: string | Buffer): void {
    mkdirSync(dirname(path), { recursive: true });
    if (extname(path) === ".zeo" && typeof source === "string"
        && source.includes("intrinsic.") && !source.includes("use intrinsic;")) {
        source += "\nuse intrinsic;\n";
    }
    writeFileSync(path, source);
}

export function readText(path: string): string {
    return readFileSync(path, "utf8");
}

export function readDirectory(path: string): string[] {
    return readdirSync(path).map(entry => join(path, entry));
}

export function extension(path: string): string {
    return extname(path).slice(1);
}

export function success(output: Output): void {
    assert.equal(output.status, 0, describe(output));
}

export function exitCode(output: Output, expected: number): void {
    assert.equal(output.status, expected, describe(output));
}

type CommandOptions = {
    cwd?: string;
    env?: Record<string, string | undefined>;
    clearEnv?: boolean;
};

export function testContext(compiler: string, cwd: string, deadline: number): Context {
    function processOptions(options: CommandOptions, command: string) {
        const env = options.clearEnv ? {} : { ...process.env };
        const overrides = { ZEO_OUTPUT: undefined, ...options.env };
        for (const key of Object.keys(env)) {
            if (Object.hasOwn(overrides, windows ? key.toUpperCase() : key)) delete env[key];
        }
        for (const [key, value] of Object.entries(overrides)) {
            if (value !== undefined) env[key] = value;
        }
        const remaining = Math.floor(deadline - performance.now());
        assert.ok(remaining > 0, `case deadline reached before ${command}`);
        return {
            cwd: options.cwd ?? cwd,
            env,
            timeout: Math.min(60_000, remaining),
            killSignal: "SIGKILL" as const,
            maxBuffer: 8 * 1024 * 1024,
            windowsHide: true,
            encoding: "utf8" as const,
        };
    }

    function execute(executable: string, args: string[], options: CommandOptions = {}): Output {
        const command = JSON.stringify([executable, ...args]);
        const result = spawnSync(executable, args, processOptions(options, command));
        const { stdout, stderr, status } = result;
        assert.ok(!result.error && status !== null,
            `${command}\n${result.error ?? result.signal}\nstdout: ${stdout}\nstderr: ${stderr}`);
        return { command, status, stdout, stderr };
    }

    async function zeoAsync(args: string[]): Promise<Output> {
        const command = JSON.stringify([compiler, ...args]);
        try {
            const output = await execFileAsync(compiler, args, processOptions({}, command));
            return { command, status: 0, ...output };
        } catch (error) {
            assert.fail(`${command}\n${error instanceof Error ? error.message : String(error)}`);
        }
    }

    const path = (relative: string) => join(cwd, relative);
    const executable = () => path("program" + exeSuffix);
    const zeo = (args: string[], options?: CommandOptions) => execute(compiler, args, options);
    const writeFile = (relative: string, contents: string | Buffer) => {
        const destination = path(relative);
        writeSource(destination, contents);
        return destination;
    };

    return {
        compiler, cwd, path, executable, zeo, zeoAsync, execute, writeFile,
        workspace: (prefix: string): Context => testContext(compiler, mkdtempSync(path(prefix + "-")), deadline),
        source: (contents: string) => writeFile("input.zeo", contents),
        build(source: string, output: string, kind: string, inputs: string[]) {
            return zeo(["build", source, "-o", output, "--kind", kind, "--explain",
                ...inputs.flatMap(input => ["--link-input", input])]);
        },
        buildProgram(source: string) {
            const cache = extname(source) === ".toml" ? [] : ["--no-cache"];
            return zeo(["build", source, "-o", executable(), ...cache]);
        },
        emit(contents: string) {
            return zeo(["emit-c", writeFile("input.zeo", contents), "-o", path("output.c")]);
        },
        native(sources: string[], optimized: boolean) {
            const cc = process.env.CC ?? (windows ? "cl" : "cc");
            const msvc = ["cl", "clang-cl"].includes(basename(cc, extname(cc)).toLowerCase());
            const output = path("fixture" + exeSuffix);
            const args = msvc
                ? ["/nologo", "/std:c11", optimized ? "/O2" : "/Od", "/Fe" + output]
                : ["-std=c11", "-pedantic-errors", optimized ? "-O2" : "-O0", "-o", output];
            success(execute(cc, [...args, ...sources]));
            return output;
        },
    };
}

export function configureWindowsSdk(): void {
    const result = spawnSync(process.execPath, [join(root, "scripts/dev.ts"), "env"], {
        cwd: root,
        encoding: "utf8",
        timeout: 30_000,
        killSignal: "SIGKILL",
        windowsHide: true,
    });
    assert.equal(result.status, 0, `Windows SDK setup failed: ${result.error ?? result.stderr}`);
    const { PATH, Path, ...variables } = JSON.parse(result.stdout);
    const configuredPath = PATH ?? Path;
    assert.ok(Array.isArray(configuredPath), "Windows SDK setup did not return PATH");
    Object.assign(process.env, variables, { PATH: configuredPath.join(";") });
}
