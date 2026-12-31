import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { appendFileSync, mkdirSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { basename, dirname, extname, join } from "node:path";
import { lines, root } from "../cli/support.ts";

export { lines, root };
export { suffix } from "../../scripts/cli/runtime.ts";

export type CommandOptions = {
    cwd?: string;
    env?: Record<string, string | undefined>;
    runtime?: boolean;
    timeoutMs?: number;
    input?: string | Buffer;
    inheritEnv?: boolean;
};

export type Output = {
    command: string;
    status: number | null;
    signal: NodeJS.Signals | null;
    stdout: string;
    stderr: string;
    stderrBytes: Buffer;
};

export function describe(result: Output): string {
    return `${result.command}\nexit ${result.status ?? result.signal}\nstdout:\n${result.stdout}\nstderr:\n${result.stderr}`;
}

export function succeed(result: Output): void {
    assert.equal(result.status, 0, describe(result));
}

export function reject(result: Output): void {
    assert.notEqual(result.status, 0, describe(result));
}

export function rejectWithDiagnostic(result: Output, diagnostic: string): void {
    assert.equal(result.status, 1, describe(result));
    assert.ok(result.stderr.includes(`error: ${diagnostic}`), describe(result));
}

export function expectPanic(result: Output, reason: string): void {
    assert.equal(result.status, 101, describe(result));
    assert.ok(lines(result.stderr).includes(`Zeo panic: ${reason}`), describe(result));
}

export function read(path: string): string {
    return readFileSync(path, "utf8");
}

export function write(path: string, contents: string): void {
    mkdirSync(dirname(path), { recursive: true });
    writeFileSync(path, contents);
}

export function cCompiler(): string {
    return process.env.CC ?? (process.platform === "win32" ? "cl" : "cc");
}

export function driverName(compiler: string): string {
    return basename(compiler, extname(compiler)).toLowerCase();
}

export function isMsvc(compiler: string): boolean {
    return ["cl", "clang-cl"].includes(driverName(compiler));
}

export function splitOnce(text: string, separator: string): [string, string] {
    const index = text.indexOf(separator);
    assert.ok(index >= 0, `missing ${JSON.stringify(separator)} in:\n${text}`);
    return [text.slice(0, index), text.slice(index + separator.length)];
}

export function byteOffset(source: string, substring: string): number {
    const index = source.indexOf(substring);
    assert.ok(index >= 0, `missing source fragment ${JSON.stringify(substring)}`);
    return Buffer.byteLength(source.slice(0, index));
}

export function cSymbol(code: string, returnType: string, parameter = "("): string {
    const line = lines(code).find(line => line.startsWith(returnType) && line.includes(parameter));
    assert.ok(line, `no emitted declaration matching ${returnType} with ${parameter} in:\n${code}`);
    return splitOnce(line.slice(returnType.length), "(")[0];
}

export function testContext(compiler: string, directory: string, deadline: number, log: string) {
    function exec(executable: string, args: string[], options: CommandOptions = {}): Output {
        const command = JSON.stringify([executable, ...args]);
        const cwd = options.cwd ?? root;
        const overrides = { ZEO_OUTPUT: undefined, ...options.env };
        const env = options.inheritEnv === false ? {} : { ...process.env };
        for (const key of Object.keys(env)) {
            const match = process.platform === "win32" ? key.toUpperCase() : key;
            if (Object.hasOwn(overrides, match)) delete env[key];
        }
        for (const [key, value] of Object.entries(overrides)) {
            if (value !== undefined) env[key] = value;
        }
        const timeout = Math.min(options.runtime ? 10_000 : (options.timeoutMs ?? 60_000), Math.floor(deadline - performance.now()));
        assert.ok(timeout > 0, `deadline reached before ${command}`);
        const environment = Object.entries(overrides).map(([key, value]) => [key, value ?? null]);
        appendFileSync(log, `\n${command}\ncwd ${cwd}\nenvironment overrides ${JSON.stringify(environment)}\n`);
        const result = spawnSync(executable, args, {
            cwd, env, timeout, input: options.input, maxBuffer: 8 * 1024 * 1024,
            killSignal: "SIGKILL", windowsHide: true,
        });
        const stderrBytes = result.stderr ?? Buffer.alloc(0);
        const output = {
            command, status: result.status, signal: result.signal,
            stdout: result.stdout?.toString("utf8") ?? "", stderr: stderrBytes.toString("utf8"), stderrBytes,
        };
        appendFileSync(log, `${describe(output)}\n${result.error ?? ""}\n`);
        assert.ok(!result.error && (result.status !== null || (options.runtime && result.signal !== null)),
            `command failed to start or finish within ${timeout} ms\n${result.error ?? ""}\n${describe(output)}`);
        return output;
    }

    const zeo = (args: string[], options?: CommandOptions) => exec(compiler, args, options);
    const run = (executable: string, args: string[] = []) => exec(executable, args, { runtime: true });

    function workspace() {
        const directoryPath = mkdtempSync(join(directory, "ws-"));
        const path = (relative: string) => join(directoryPath, relative);
        const executable = () => path(process.platform === "win32" ? "program.exe" : "program");

        function writeFile(relative: string, contents: string): string {
            const destination = path(relative);
            if (extname(destination) === ".zeo" && contents.includes("intrinsic.") && !contents.includes("use intrinsic;")) {
                contents += "\nuse intrinsic;\n";
            }
            write(destination, contents);
            return destination;
        }

        const source = (contents: string) => writeFile("input.zeo", contents);
        const runExe = (args?: string[]) => run(executable(), args);
        const buildProgram = (input: string) => zeo(["build", input, "-o", executable(),
            ...(extname(input) === ".toml" ? [] : ["--no-cache"])]);
        const programCommand = (contents: string, build: boolean) => build
            ? zeo(["build", source(contents), "-o", executable(), "--no-cache"])
            : zeo(["emit-c", source(contents), "-o", path("output.c")]);

        function compileFloatDriver(inputs: string | string[], optimized: boolean): Output {
            const sources = typeof inputs === "string" ? [inputs] : inputs;
            for (const file of sources) {
                const text = read(file);
                if (!text.endsWith("\n")) write(file, text + "\n");
            }
            const cc = cCompiler();
            const args = isMsvc(cc)
                ? ["/nologo", "/std:c11", "/TC", "/fp:strict", optimized ? "/O2" : "/Od",
                    `/Fo${directoryPath}\\`, `/Fe${executable()}`, ...sources]
                : ["-std=c11", "-pedantic-errors", "-ffp-contract=off", "-frounding-math",
                    "-fexcess-precision=standard", optimized ? "-O3" : "-O0",
                    "-o", executable(), ...sources, "-lm"];
            return exec(cc, args, { cwd: directoryPath });
        }

        return {
            directory: directoryPath, path, executable, source, write: writeFile, runExe, buildProgram, programCommand,
            zeo: (args: string[]) => zeo(args, { cwd: directoryPath }),
            compileFloatDriver,
            runProgram(contents: string) {
                succeed(programCommand(contents, true));
                const result = runExe();
                assert.equal(result.status, 42, describe(result));
            },
        };
    }

    return { exec, zeo, run, workspace };
}

export type Context = ReturnType<typeof testContext>;
export type Case = (context: Context) => void;
export type Suite = Record<string, Case | { run: Case; unavailable: () => string | undefined }>;
