import { spawn } from "node:child_process";
import { closeSync, createReadStream, openSync, statSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { createInterface } from "node:readline";
import { StringDecoder } from "node:string_decoder";
import { benchmarkSignal, cli, digest, integer, median, newDirectory, now, runCli, terminateChild, UsageError } from "../shared/harness.ts";
import { stageRuntimeRoot } from "../shared/runtime_inputs.ts";

type Phase = {
    wall_ns: number;
    compiler_cpu_ns: number;
    child_cpu_ns: number;
    calls: number;
    child_samples: number;
    child_missing: number;
};

type Trace = {
    kind: "zeo.build.trace.v1";
    success: boolean;
    complete: boolean;
    critical_path_wall_ns: number;
    generated_files: number;
    generated_bytes: number;
    frontend_cache_hits: number;
    frontend_cache_misses: number;
    object_hits: number;
    object_misses: number;
    link_hits: number;
    link_misses: number;
    msvc_generated_preprocesses?: number;
    msvc_generated_transcript_bytes?: number;
    msvc_generated_proof_hits?: number;
    executable_bytes: number | null;
    sampled_peak_scratch_bytes: number | null;
    scratch_samples: number | null;
    scratch_failed_samples: number | null;
    retained_cache_bytes: number | null;
    peak_compiler_resident_bytes: number | null;
    peak_native_compiles_in_flight?: number;
    sampled_peak_native_compiles_running?: number | null;
    sampled_peak_native_workers_resident_bytes?: number | null;
    peak_native_worker_resident_bytes?: number | null;
    native_worker_samples?: number | null;
    native_compiles_cancelled?: number;
    phases: Record<string, Phase>;
    slow_units: {
        unit: string;
        unit_id: number;
        wall_ns: number;
        start_ns: number;
        compiler_cpu_ns?: number | null;
        child_cpu_ns?: number | null;
        cancelled?: boolean;
    }[];
};

export async function readTrace(stderr: string): Promise<Trace | null> {
    return parseTrace(createInterface({ input: createReadStream(stderr), crlfDelay: Infinity }));
}

export async function parseTrace(lines: Iterable<string> | AsyncIterable<string>): Promise<Trace | null> {
    let trace: Trace | null = null;
    for await (const line of lines) {
        if (!line.startsWith('{"kind":"zeo.build.trace.v1",')) continue;
        if (trace) throw new Error("multiple build trace records");
        trace = JSON.parse(line) as Trace;
    }
    if (trace) {
        const wall = Object.values(trace.phases).reduce((sum, phase) => sum + phase.wall_ns, 0);
        if (!trace.complete || wall !== trace.critical_path_wall_ns) throw new Error("incomplete build trace or unbalanced wall time");
    }
    return trace;
}

export async function capture(
    args: string[], directory: string, timeout: number, env: NodeJS.ProcessEnv, cwd?: string,
    isUsefulDiagnostic?: (line: string) => boolean,
) {
    const stdout = join(directory, "stdout.log");
    const stderr = join(directory, "stderr.log");
    const signal = benchmarkSignal();
    signal?.throwIfAborted();
    const out = openSync(stdout, "wx");
    let err: number | undefined;
    let timedOut = false;
    let launchError: string | undefined;
    const started = now();
    let exit: number | null = null;
    let exitSignal: NodeJS.Signals | null = null;
    let firstDiagnosticSeconds: number | undefined;
    try {
        err = openSync(stderr, "wx");
        try {
            const child = spawn(args[0], args.slice(1), {
                stdio: ["ignore", out, isUsefulDiagnostic ? "pipe" : err], env, cwd,
                detached: process.platform !== "win32", windowsHide: true,
            });
            if (isUsefulDiagnostic && child.stderr) {
                const diagnosticLog = err;
                const decoder = new StringDecoder("utf8");
                let pending = "";
                child.stderr.on("data", (chunk: Buffer) => {
                    if (firstDiagnosticSeconds === undefined) {
                        pending += decoder.write(chunk);
                        let newline = pending.indexOf("\n");
                        while (newline !== -1) {
                            if (isUsefulDiagnostic(pending.slice(0, newline))) {
                                firstDiagnosticSeconds = now() - started;
                                pending = "";
                                break;
                            }
                            pending = pending.slice(newline + 1);
                            newline = pending.indexOf("\n");
                        }
                    }
                    writeFileSync(diagnosticLog, chunk);
                });
                child.stderr.on("end", () => {
                    if (firstDiagnosticSeconds === undefined && isUsefulDiagnostic(pending + decoder.end())) {
                        firstDiagnosticSeconds = now() - started;
                    }
                });
            }
            let stopping: Promise<void> | undefined;
            const stop = () => {
                if (process.platform === "win32" || !child.pid) {
                    terminateChild(child);
                    return;
                }
                if (stopping) return;
                try {
                    process.kill(-child.pid, "SIGTERM");
                } catch (error) {
                    if ((error as NodeJS.ErrnoException).code !== "ESRCH") throw error;
                    return;
                }
                // The driver can terminate and reap its separately grouped native jobs.
                stopping = new Promise(resolve => setTimeout(() => {
                    terminateChild(child);
                    resolve();
                }, 250));
            };
            const deadline = setTimeout(() => { timedOut = true; stop(); }, timeout * 1000);
            const progress = setInterval(() => console.error(`  ${Math.floor(now() - started)}s elapsed (${directory})`), 15000);
            signal?.addEventListener("abort", stop, { once: true });
            try {
                [exit, exitSignal] = await new Promise<[number | null, NodeJS.Signals | null]>(done => {
                    child.once("error", error => { launchError = String(error); });
                    child.once("close", (code, stoppedBy) => done([code, stoppedBy]));
                });
            } finally {
                clearTimeout(deadline);
                clearInterval(progress);
                signal?.removeEventListener("abort", stop);
                await stopping;
            }
        } catch (error) {
            launchError = String(error);
        }
        if (launchError) writeFileSync(err, launchError + "\n");
    } finally {
        closeSync(out);
        if (err !== undefined) closeSync(err);
    }
    const wall_seconds = now() - started;
    return { args, stdout, stderr, exit, exitSignal, timedOut, interrupted: signal?.aborted ?? false, launchError, wall_seconds,
        ...(firstDiagnosticSeconds === undefined ? {} : { first_diagnostic_seconds: firstDiagnosticSeconds }) };
}

export function validBuild(result: Awaited<ReturnType<typeof capture>>): boolean {
    return result.exit === 0 && !result.timedOut && !result.interrupted && result.launchError === undefined;
}

export function traceEnvironment(enabled: boolean, progress: boolean, resources: boolean): NodeJS.ProcessEnv {
    return {
        ...process.env,
        ZEO_BUILD_TRACE: enabled ? "1" : "0",
        ZEO_BUILD_TRACE_PROGRESS: enabled && progress ? "1" : "0",
        ZEO_BUILD_TRACE_RESOURCES: enabled && resources ? "1" : "0",
    };
}

async function main(): Promise<number> {
    const config = cli("src/build/build_trace.ts --compiler PATH --output DIR [--samples N] [--timeout SECONDS] [--progress] [--resources] [--overhead] [--baseline-compiler PATH] -- INPUT [BUILD OPTIONS]", {
        compiler: { type: "string" }, output: { type: "string" }, samples: { type: "string", default: "1" },
        timeout: { type: "string", default: "300" }, progress: { type: "boolean" },
        resources: { type: "boolean" }, overhead: { type: "boolean" }, "baseline-compiler": { type: "string" },
    }, true);
    if (!config) return 0;
    const compiler = resolve(config.required("compiler"));
    const output = resolve(config.required("output"));
    const samples = integer(config.required("samples"));
    const timeout = integer(config.required("timeout"));
    if (samples < 1 || timeout < 1 || timeout > 2_147_483) throw new UsageError("samples and timeout must be positive and the timeout must fit the system timer");
    const options = config.positionals;
    if (!options.length || options.some(arg => ["-o", "--output", "--cache-dir", "--no-cache"].includes(arg.split("=")[0]))) {
        throw new UsageError("supply build input/options after -- and let the benchmark set the output and cache paths");
    }
    const baseline = config.values["baseline-compiler"] ? resolve(config.required("baseline-compiler")) : null;
    const compiler_sha256 = digest(compiler);
    const baseline_sha256 = baseline ? digest(baseline) : null;
    newDirectory(output);
    if (baseline) {
        const flag = options.indexOf("--runtime-root");
        if (flag === options.length - 1) throw new UsageError("--runtime-root requires a directory");
        const runtime = stageRuntimeRoot(join(output, "runtime-inputs"), flag >= 0 ? resolve(options[flag + 1]) : undefined);
        if (flag >= 0) options[flag + 1] = runtime;
        else options.push("--runtime-root", runtime);
    }
    const overhead = config.flags.has("overhead") || baseline !== null;
    const progress = config.flags.has("progress");
    const resources = config.flags.has("resources");
    const runs = [];
    for (let sample = 1; sample <= samples; sample++) {
        const modes = overhead ? ["control", "trace"] : ["trace"];
        if (baseline) modes.push("baseline");
        if (sample % 2 === 0) modes.reverse();
        for (const mode of modes) {
            const directory = join(output, `${sample}-${mode}`);
            newDirectory(directory);
            const cache = join(directory, "cache");
            const executable = join(directory, process.platform === "win32" ? "program.exe" : "program");
            const args = [mode === "baseline" && baseline ? baseline : compiler, "build", ...options, "--cache-dir", cache, "-o", executable];
            for (const state of ["cold", "warm"]) {
                const caseDirectory = join(directory, state);
                newDirectory(caseDirectory);
                console.error(`Build trace ${sample}/${samples} ${mode} ${state}`);
                const result = await capture(args, caseDirectory, timeout, traceEnvironment(mode === "trace", progress, resources));
                let trace = null;
                let error;
                let executable_bytes;
                try {
                    trace = await readTrace(result.stderr);
                    if (trace && !result.timedOut && trace.success !== validBuild(result)) throw new Error("trace and compiler status disagree");
                    if (mode !== "trace" && trace) throw new Error("trace-disabled build emitted a trace");
                    if (validBuild(result)) {
                        executable_bytes = statSync(executable).size;
                        if (mode === "trace" && !trace) throw new Error("compiler produced no build trace");
                    }
                } catch (problem) { error = String(problem); }
                runs.push({ sample, mode, state, ...result, executable_bytes, trace, error });
                const medians = Object.fromEntries(["cold", "warm"].map(state => [state, Object.fromEntries(modes.map(mode => [mode,
                    median(runs.filter(run => run.mode === mode && run.state === state && validBuild(run) && !run.error).map(run => run.wall_seconds)),
                ]))]));
                writeFileSync(join(output, "summary.json"), JSON.stringify({ compiler, compiler_sha256, baseline, baseline_sha256, platform: process.platform, architecture: process.arch,
                    options, timeout, progress, resources, medians, runs }, null, 2) + "\n");
                if (!validBuild(result) || error) {
                    console.error(error ?? result.launchError ?? (result.timedOut ? `deadline exceeded after ${timeout}s` : `compiler failed (${result.exit ?? result.exitSignal})`));
                    console.error(`Build trace logs are in ${caseDirectory}`);
                    return 1;
                }
            }
        }
    }
    return 0;
}

await runCli(import.meta.main, main);
