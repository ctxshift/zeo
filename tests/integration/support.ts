import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import { appendFileSync, readdirSync } from "node:fs";
import { extname, join } from "node:path";
import { promisify } from "node:util";
import {
    cCompiler,
    describe,
    isMsvc,
    read,
    type Context as ProgramContext,
    type Output,
    root,
    testContext,
    succeed,
    write,
} from "../programs/support.ts";
import { toolchain, Workspace as WasiWorkspace } from "../wasi-wit/support.ts";

export * from "../programs/support.ts";

export function reject(result: Output): void {
    assert.equal(result.status, 1, describe(result));
    assert.match(result.stderr, /\berror:|"severity"\s*:\s*"error"/, describe(result));
}

export function writeSource(path: string, source: string): void {
    if (extname(path) === ".zeo" && source.includes("intrinsic.") && !source.includes("use intrinsic;")) {
        source += "\nuse intrinsic;\n";
    }
    write(path, source);
}

export function compileGeneric(
    context: ProgramContext,
    workspace: ReturnType<ProgramContext["workspace"]>,
    source: string,
    command: "build" | "emit-c",
) {
    return context.zeo([
        command,
        workspace.write("main.zeo", source),
        "-o",
        workspace.path(command === "build" ? "out.exe" : "out.c"),
        ...(command === "build" ? ["--no-cache"] : []),
    ]);
}

export function range(start: number, end: number): number[] {
    return Array.from({ length: Math.max(0, end - start) }, (_, index) => start + index);
}

export function listPaths(directory: string): string[] {
    return readdirSync(directory).map((name) => join(directory, name));
}

export function compileDriver(
    context: ProgramContext,
    workspace: ReturnType<ProgramContext["workspace"]>,
    driver: string,
    executable: string,
    optimized: boolean,
    unixLibraries: string[] = [],
): void {
    const compiler = cCompiler();
    const args = isMsvc(compiler)
        ? [
              "/nologo",
              "/std:c17",
              "/TC",
              optimized ? "/O2" : "/Od",
              `/Fo${workspace.path("driver.obj")}`,
              `/Fe${executable}`,
              driver,
          ]
        : ["-std=c17", "-pedantic-errors", optimized ? "-O2" : "-O0", driver, "-o", executable, ...unixLibraries];
    succeed(context.exec(compiler, args, { cwd: workspace.directory }));
}

export function integrationContext(compiler: string, directory: string, deadline: number, log: string) {
    const resolveTool = toolchain(compiler, root, log);
    return {
        ...testContext(compiler, directory, deadline, log),
        compiler,
        wasmTool(name: Parameters<typeof resolveTool>[0]) {
            return resolveTool(name, deadline);
        },
        wasi() {
            return new WasiWorkspace(directory, deadline, log, resolveTool);
        },
        async concurrentBuilds(commands: string[][]): Promise<string[]> {
            const exec = promisify(execFile);
            const env = Object.fromEntries(
                Object.entries(process.env).filter(([key]) => key.toUpperCase() !== "ZEO_OUTPUT"),
            );
            const results = await Promise.allSettled(
                commands.map(async (args) => {
                    const timeout = Math.min(60_000, Math.floor(deadline - performance.now()));
                    if (timeout <= 0) throw new Error("deadline reached before build");
                    const command = JSON.stringify([compiler, ...args]);
                    try {
                        const { stdout, stderr } = await exec(compiler, args, {
                            cwd: root,
                            env,
                            timeout,
                            killSignal: "SIGKILL",
                            windowsHide: true,
                            maxBuffer: 8 * 1024 * 1024,
                        });
                        appendFileSync(log, `\n${command}\nexit 0\nstdout:\n${stdout}\nstderr:\n${stderr}\n`);
                        return stderr;
                    } catch (error) {
                        appendFileSync(log, `\n${command}\n${error}\n`);
                        throw error;
                    }
                }),
            );
            return results.map((result) => {
                if (result.status === "rejected") throw result.reason;
                return result.value;
            });
        },
    };
}

export type Context = ReturnType<typeof integrationContext>;

export function initMinimalApp(context: Context) {
    const workspace = context.workspace();
    succeed(workspace.zeo(["init"]));
    const manifest = read(workspace.path("package.toml"));
    const dependencies = manifest.indexOf("[dependencies]\n");
    const targets = manifest.indexOf("[targets.app]");
    assert.ok(dependencies >= 0 && targets > dependencies, manifest);
    workspace.write("package.toml", manifest.slice(0, dependencies) + manifest.slice(targets));
    return workspace;
}
