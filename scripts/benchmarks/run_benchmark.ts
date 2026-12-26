import { spawn } from "node:child_process";
import { existsSync, readFileSync } from "node:fs";
import { basename, join, resolve } from "node:path";
import { constants } from "node:os";
import { command, relativePath, root as benchmarks } from "../../benchmarks/src/shared/harness.ts";
import { benchmarkInputs, fixtureInputs, inputSchema } from "../../benchmarks/src/shared/input_identity.ts";
import { repositoryRoot } from "../../benchmarks/src/shared/paths.ts";
import { defaultHistory, incompleteAcceptance, record, render } from "./benchmark_history.ts";
import { digest, parseReport, string } from "./report_data.ts";
import type { JsonObject } from "./report_data.ts";

const directRunners = new Map([
    ["--direct-wasm", "src/interop/direct_wasm.ts"], ["--cpp-interop", "src/interop/cpp_interop.ts"], ["--game-loop", "src/interop/game_loop.ts"],
    ["--wasi-http-service", "src/wasi/wasi_http_service.ts"], ["--wasi-custom", "src/wasi/wasi_custom.ts"], ["--wasi-command", "src/wasi/wasi_command.ts"],
]);

function options(args: string[], names: string[]): Map<string, string> {
    const values = new Map<string, string>();
    for (let index = 0; index < args.length; index++) {
        const argument = args[index];
        if (argument === "--") break;
        const equal = argument.indexOf("=");
        const name = equal === -1 ? argument : argument.slice(0, equal);
        if (!names.includes(name)) continue;
        const value = equal === -1 ? args[++index] : argument.slice(equal + 1);
        if (!value || (equal === -1 && value.startsWith("--"))) throw new Error(`${name} requires a value`);
        values.set(name, value);
    }
    return values;
}

function integer(value: string): number {
    if (!/^[+-]?\d+$/.test(value.trim()) || !Number.isSafeInteger(Number(value))) throw new Error(`invalid integer: ${value}`);
    return Number(value);
}

export function inputContext(args: string[]): JsonObject {
    const selected = options(args, ["--fixture", "--timeout", "--variant", "--timings"]);
    const fixture = selected.get("--fixture") ?? join(benchmarks, "fixtures/build");
    const timings = selected.get("--timings") ?? "on";
    if (timings !== "on" && timings !== "off") throw new Error("--timings requires on or off");
    const spec = parseReport(readFileSync(join(fixture, "fixture.json"), "utf8"));
    return {
        name: string(spec.name, "fixture name"), input_schema: inputSchema,
        fixture: fixtureInputs(fixture), harness: benchmarkInputs(),
        timeout_seconds: integer(selected.get("--timeout") ?? "300"), variant: integer(selected.get("--variant") ?? "0"),
        compiler_timings: timings,
    };
}

export function runHarness(script: string, args: string[], cwd?: string): Promise<number> {
    return new Promise((resolve, reject) => {
        const child = spawn(process.execPath, [script, ...args], {
            cwd,
            stdio: ["inherit", "inherit", "inherit", "ipc"],
        });
        let interrupted = false;
        const interrupt = () => {
            if (interrupted) return;
            interrupted = true;
            // Windows child.kill("SIGINT") terminates the process before it can checkpoint.
            if (child.connected) child.send("benchmark-interrupt", () => {});
        };
        process.on("SIGINT", interrupt);
        child.once("error", error => {
            process.off("SIGINT", interrupt);
            reject(error);
        });
        child.once("close", (status, signal) => {
            process.off("SIGINT", interrupt);
            if (interrupted || signal === "SIGINT") resolve(130);
            else resolve(status ?? (signal ? 128 + constants.signals[signal] : 1));
        });
    });
}

type RunOptions = {
    history?: string;
    launch?: (script: string, args: string[]) => Promise<number>;
};

export async function runBenchmark(args: string[], { history = defaultHistory, launch = runHarness }: RunOptions = {}): Promise<number> {
    for (const [flag, file] of directRunners) {
        const index = args.indexOf(flag);
        if (index !== -1) return launch(join(benchmarks, file), args.toSpliced(index, 1));
    }
    const acceptance = args[0] === "--acceptance";
    if (acceptance) args = args.slice(1);
    const runner = join(benchmarks, acceptance ? "src/build/acceptance.ts" : "src/build/run.ts");
    let output: string | undefined;
    try {
        output = options(args, ["--output"]).get("--output");
    } catch {
        // The runner reports invalid arguments with its usage exit status.
        return launch(runner, args);
    }
    if (output === undefined) return launch(runner, args);

    const report = join(output, "report.json");
    const existed = existsSync(report);
    const revision = await command(["git", "rev-parse", "HEAD"], 10);
    const checkoutRevision = revision.exit === 0 ? revision.stdout.trim() : null;
    let context: JsonObject | null = null;
    if (!acceptance && !existed) {
        try {
            context = inputContext(args);
        } catch {
            // The runner validates these inputs before it measures anything.
        }
    }
    const code = await launch(runner, args);
    if (!existed && existsSync(report)) {
        const data = parseReport(readFileSync(report, "utf8"));
        const partial = code === 130 || (acceptance && incompleteAcceptance(data));
        if (context !== null) {
            try {
                if (digest(context) !== digest(inputContext(args))) context = null;
            } catch {
                // Retain the report without claiming the measured inputs stayed the same.
                context = null;
            }
        }
        record(report, { history, label: basename(resolve(output)), checkoutRevision, partial, context });
        render(history);
        console.log(`Benchmark report preserved in ${history === defaultHistory ? relativePath(repositoryRoot, history) : history}`);
    }
    return code;
}

export function main(args: string[]): Promise<number> {
    return runBenchmark(args);
}

if (process.argv[1] && resolve(process.argv[1]) === import.meta.filename) {
    try {
        process.exitCode = await main(process.argv.slice(2));
    } catch (error) {
        console.error(error instanceof Error ? error.message : error);
        process.exitCode = 1;
    }
}
