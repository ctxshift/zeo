import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { appendFileSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";

const managedTools = ["sdk", "runtime", "validator", "bindgen"] as const;
type ManagedTool = typeof managedTools[number];
type Tool = ManagedTool | "zeo" | "wac";
type Output = { stdout: string; stderr: string; status: number; output: string };

export function read(path: string): string {
    return readFileSync(path, "utf8");
}

export function write(path: string, text: string): void {
    mkdirSync(dirname(path), { recursive: true });
    writeFileSync(path, text);
}

export function fixtures(group: string) {
    return (directory: string) => (name: string) =>
        read(join(import.meta.dirname, "fixtures", group, directory, name));
}

export function succeed(result: Output): Output {
    assert.equal(result.status, 0, result.output);
    return result;
}

export function reject(result: Output): Output {
    assert.notEqual(result.status, 0, result.output);
    return result;
}

export function command(executable: string, args: string[], cwd: string, deadline: number, log: string, limit = 60_000): Output {
    const start = performance.now();
    const timeout = Math.min(limit, Math.floor(deadline - start));
    const invocation = JSON.stringify([executable, ...args]);
    assert.ok(timeout > 0, "case or suite deadline exceeded");
    appendFileSync(log, `\n${invocation}\ncwd ${cwd}\n`);
    const result = spawnSync(executable, args, {
        cwd, encoding: "utf8", timeout, maxBuffer: 8 * 1024 * 1024,
        killSignal: "SIGKILL", windowsHide: true,
    });
    const elapsed = performance.now() - start;
    const output = `${invocation}\nexit ${result.status ?? result.signal} after ${Math.round(elapsed)} ms\n`
        + `stdout:\n${result.stdout ?? ""}\nstderr:\n${result.stderr ?? ""}`;
    appendFileSync(log, `${output}\n${result.error ?? ""}\n`);
    assert.ok(!result.error && result.status !== null,
        `command failed to finish within its ${timeout} ms budget or could not start\n${result.error ?? ""}\n${output}`);
    assert.ok(elapsed < limit && performance.now() < deadline, `command exceeded its time budget\n${output}`);
    return { status: result.status, stdout: result.stdout, stderr: result.stderr, output };
}

export function toolchain(compiler: string, cwd: string, log: string) {
    let installed: Record<ManagedTool, string> | undefined;
    let composer: string | undefined;
    return (tool: Tool, deadline: number): string => {
        if (tool === "zeo") return compiler;
        if (tool === "wac") {
            if (composer) return composer;
            const selected = process.env.ZEO_WAC;
            assert.ok(selected, "set ZEO_WAC to the patched WAC executable for component composition");
            succeed(command(selected, ["--version"], cwd, deadline, log));
            composer = selected;
            return composer;
        }
        if (!installed) {
            const doctor = command(compiler, ["doctor", "wasm"], cwd, deadline, log);
            assert.equal(doctor.status, 0, `run zeo setup wasm to install the managed WASI toolchain\n${doctor.output}`);
            const receiptPath = /^ {2}receipt: (.+)$/m.exec(doctor.stdout)?.[1].trim();
            assert.ok(receiptPath, `zeo doctor wasm did not report a managed toolchain receipt\n${doctor.output}`);
            const receipt = JSON.parse(read(receiptPath));
            const paths = managedTools.map(name => {
                const path = receipt[name]?.path;
                assert.ok(typeof path === "string" && path.length, `missing ${name} path in ${receiptPath}`);
                return [name, path];
            });
            installed = Object.fromEntries(paths) as Record<ManagedTool, string>;
        }
        return installed[tool];
    };
}

export class Workspace {
    #trials = 0;
    #directory: string;
    #deadline: number;
    #log: string;
    #resolveTool: ReturnType<typeof toolchain>;

    constructor(
        directory: string,
        deadline: number,
        log: string,
        resolveTool: ReturnType<typeof toolchain>,
    ) {
        this.#directory = directory;
        this.#deadline = deadline;
        this.#log = log;
        this.#resolveTool = resolveTool;
    }

    command(tool: Tool, args: string[], cwd = this.#directory, timeout?: number): Output {
        return command(this.#resolveTool(tool, this.#deadline), args, cwd, this.#deadline, this.#log, timeout);
    }

    bind(wit: string, world: string, generated: string): void {
        mkdirSync(generated, { recursive: true });
        succeed(this.command("bindgen", ["c", wit, "--world", world, "--out-dir", generated]));
    }

    reactor(source: string, generated: string, world: string, artifact: string,
        { include = true, options = [], cwd }: { include?: boolean; options?: string[]; cwd?: string } = {},
    ): void {
        const includes = include ? ["-I", generated] : [];
        succeed(this.command("sdk", [
            "--target=wasm32-wasip3", "-mexec-model=reactor", ...options, ...includes, source,
            join(generated, `${world}.c`), join(generated, `${world}_component_type.o`), "-o", artifact,
        ], cwd));
    }

    plug(root: string, component: string, artifact: string): void {
        succeed(this.command("wac", ["plug", root, "--plug", component, "-o", artifact]));
    }

    invoke(component: string, call: string, expected: string, timeout?: number, flags: string[] = []): void {
        const result = succeed(this.command("runtime", ["run", ...flags, "--invoke", call, component], undefined, timeout));
        assert.equal(result.stdout.trim(), expected, result.output);
    }

    validate(component: string): void {
        succeed(this.command("validator", ["validate", component]));
    }

    trial(world = "wasi:cli/command@0.3.0", wasiSource?: string) {
        const directory = join(this.#directory, `trial-${++this.#trials}`);
        const settings = wasiSource ? `wasi-sources = ['${wasiSource}']\n` : "";
        write(join(directory, "package.toml"), `${settings}manifest-version = 1
[package]
name = 'wasi-command-test'
version = '0.1.0'
source-root = 'src'
[targets.app]
kind = 'component'
root-module = 'app'
world = '${world}'
`);
        const source = (text: string) => write(join(directory, "src/app/main.zeo"), text);
        source("fn main() -> i32 { return 0; }\n");
        return {
            directory, source,
            wit: (name: string, text: string) => write(join(directory, "wit", name), text),
            check: () => this.command("zeo", ["check", "package.toml", "--target", "app"], directory),
            build: (profile: string) => {
                const artifact = join(directory, `build/${profile}.wasm`);
                succeed(this.command("zeo", ["build", "--profile", profile, "-o", artifact], directory));
                return artifact;
            },
        };
    }
}
