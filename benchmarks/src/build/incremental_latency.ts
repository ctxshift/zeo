import assert from "node:assert/strict";
import { readFileSync, statSync, writeFileSync } from "node:fs";
import { cpus, release, totalmem } from "node:os";
import { join, resolve } from "node:path";
import { expectedBehavior, latencyFixture, parserSize, seed, workloads } from "../../fixtures/generators/incremental_latency.ts";
import type { Workload } from "../../fixtures/generators/incremental_latency.ts";
import { capture, readTrace, traceEnvironment } from "./build_trace.ts";
import { observation, runtimeEnvironment } from "../runtime/runtime.ts";
import { cli, digest, files, integer, median, nativeCompiler, newDirectory, runCli, UsageError, utc } from "../shared/harness.ts";
import { fixtureInputs } from "../shared/input_identity.ts";
import { repositoryRoot } from "../shared/paths.ts";

const cases = [
    ["cold", "original"], ["unchanged", "original"], ["private-edit", "private"],
    ["public-edit", "public"], ["revert", "original"],
] as const;
const hypotheses = { small_warm_check_ms: 100, small_private_build_ms: 500,
    iteration_private_build_ms: 2000, iteration_shipping_runtime_ratio: 1.05 };
const behaviorRounds = 13;
const runtimeRounds = 50_000;
const lanes = ["latency", "trace"] as const;
const operations = ["check", "build"] as const;
type Lane = typeof lanes[number];
type Operation = typeof operations[number];
type Case = typeof cases[number][0];
type Trace = NonNullable<Awaited<ReturnType<typeof readTrace>>>;
type Result = Awaited<ReturnType<typeof capture>>;
type Diagnostic = { severity: string; message: string };
type Counters = { [name: string]: number };
type CheckStats = {
    kind: string; mode: "production" | "tests"; prior: string; eligible: number; ineligible: number;
    eligible_hits: number; eligible_checks: number; stateful: number; resolver_ns: number; checker_ns: number;
};
type TimingRow = {
    sample: number; workload: Workload; scenario: Case; lane: Lane; operation: Operation;
    process: Result; diagnostics: Diagnostic[]; cache_bytes: number; output_bytes: number;
    trace: Trace | null; outside_trace_ms: number | null;
    check_stats: CheckStats[] | null; native_counts: Counters | null; native_phases_seconds: Counters | null;
};

export function requireExit(result: Result, expected: number) {
    assert.ok(!result.timedOut && !result.interrupted && !result.launchError && !result.exitSignal && result.exit === expected,
        `expected exit ${expected}, got ${result.exit} (timeout ${result.timedOut}, interrupted ${result.interrupted}, ` +
        `signal ${result.exitSignal}, launch error ${result.launchError}); see ${result.stderr}`);
    assert.ok(Number.isFinite(result.wall_seconds) && result.wall_seconds > 0, `invalid elapsed time in ${result.stderr}`);
}

function records(text: string) {
    return text.split(/\r?\n/).filter(line => line.trimStart().startsWith("{")).map(line => JSON.parse(line));
}

export function diagnostics(text: string, rejected: boolean): Diagnostic[] {
    const items = records(text).flatMap(record => {
        if (!Object.hasOwn(record, "diagnostics")) return [];
        assert.ok(Array.isArray(record.diagnostics), "invalid diagnostic batch");
        return record.diagnostics as Diagnostic[];
    });
    assert.ok(items.every(item => typeof item?.severity === "string" && typeof item?.message === "string"), "invalid diagnostic");
    const errors = items.filter(item => item.severity === "error");
    if (rejected) {
        assert.ok(errors.some(item => /i32/.test(item.message) && /bool/.test(item.message)),
            `missing i32/bool rejection: ${JSON.stringify(errors)}`);
    } else {
        assert.equal(errors.length, 0, "successful command emitted errors");
    }
    return items;
}

function oneRecord(text: string, kind: string) {
    const matches = records(text).filter(line => line.kind === kind);
    assert.equal(matches.length, 1, `expected exactly one ${kind} record`);
    return matches[0];
}

function counts(values: Record<string, unknown>, fields: readonly string[]) {
    for (const field of fields) {
        const value = values[field];
        assert.ok(typeof value === "number" && Number.isSafeInteger(value) && value >= 0, `invalid counter ${field}`);
    }
}

export function validateTrace(trace: Trace | null, operation: Operation, success: boolean, elapsed: number) {
    assert.ok(trace?.complete === true && trace.success === success, "missing or invalid compiler trace");
    counts(trace, ["critical_path_wall_ns", "generated_files", "generated_bytes", "frontend_cache_hits",
        "frontend_cache_misses", "object_hits", "object_misses", "link_hits", "link_misses"]);
    const phases = Object.values(trace.phases);
    assert.ok(phases.length > 0, "compiler trace has no phases");
    for (const phase of phases) counts(phase, ["wall_ns", "calls", "compiler_cpu_ns", "child_cpu_ns", "child_samples", "child_missing"]);
    const wall = phases.reduce((sum, phase) => sum + phase.wall_ns, 0);
    assert.ok(wall === trace.critical_path_wall_ns && wall > 0 && wall <= elapsed * 1e9, "invalid compiler trace wall time");
    if (operation === "check") {
        assert.equal(trace.generated_files + trace.object_hits + trace.object_misses + trace.link_hits + trace.link_misses, 0,
            "check performed a native build");
        for (const name of ["lower", "emit_c", "toolchain", "preprocess", "compile_c", "link", "publish"]) {
            assert.equal(trace.phases[name]?.calls ?? 0, 0, `check entered native phase ${name}`);
        }
    } else if (success) {
        assert.ok(trace.object_hits + trace.object_misses > 0 && trace.link_hits + trace.link_misses === 1,
            "build trace did not account for objects and the linked image");
    }
    return trace;
}

export function checkStats(text: string, trace: Trace, platform = process.platform): CheckStats[] {
    const views = records(text).filter(record => record.kind === "zeo.check.cache.v1") as CheckStats[];
    assert.deepEqual(views.map(view => view.mode).sort(), ["production", "tests"], "expected both manifest check views");
    const fallback = platform === "darwin" && views.every(view => view.prior === "unavailable");
    if (fallback) assert.equal(trace.phases.check?.calls, views.length, "expected full manifest checks");
    for (const view of views) {
        counts(view, ["eligible", "ineligible", "eligible_hits", "eligible_checks", "stateful", "resolver_ns", "checker_ns"]);
        if (fallback) {
            assert.equal(view.eligible + view.ineligible + view.stateful, 0, "unexpected definition cache activity");
        } else {
            assert.ok(["missing", "loaded", "incompatible"].includes(view.prior), "invalid check cache state");
        }
        assert.ok(view.resolver_ns > 0 && view.checker_ns > 0, "missing resolver or checker timing");
        assert.equal(view.eligible_hits + view.eligible_checks, view.eligible, "incomplete definition check accounting");
    }
    assert.equal(views.reduce((total, view) => total + view.eligible_checks, 0), trace.phases.check_definition?.calls ?? 0,
        "definition checks do not match trace");
    return views;
}

function nativeTimings(stderr: string) {
    const timing = oneRecord(stderr, "zeo.timings.v1");
    assert.ok(timing.success === true && Number.isFinite(timing.total_seconds) && timing.total_seconds > 0, "invalid native timings");
    counts(timing.counts, Object.keys(timing.counts));
    assert.ok(Object.values(timing.phases_seconds).every(seconds => typeof seconds === "number" && Number.isFinite(seconds) && seconds >= 0),
        "invalid native phase timing");
    return timing as { counts: Counters; phases_seconds: Counters };
}

export function distribution(values: number[]) {
    assert.ok(values.length > 0 && values.every(value => Number.isFinite(value) && value >= 0), "invalid or missing measurement");
    const middle = median(values)!;
    return { samples: values.length, median: middle, min: Math.min(...values), max: Math.max(...values),
        mad: median(values.map(value => Math.abs(value - middle)))! };
}

export function completeDistribution(values: number[], expected: number) {
    assert.equal(values.length, expected, "incomplete sample series");
    return distribution(values);
}

function summarize(rows: TimingRow[], samples: number) {
    return Object.fromEntries(workloads.map(workload => [workload, Object.fromEntries(cases.map(([scenario]) => [scenario,
        Object.fromEntries(operations.map(operation => {
            const selected = rows.filter(row => row.workload === workload && row.scenario === scenario && row.operation === operation);
            const latency = selected.filter(row => row.lane === "latency");
            const traced = selected.filter(row => row.lane === "trace");
            const phaseNames = Object.keys(traced[0]?.trace?.phases ?? {});
            const resources = ["peak_compiler_resident_bytes", "sampled_peak_scratch_bytes", "sampled_peak_native_workers_resident_bytes"] as const;
            return [operation, {
                wall_ms: completeDistribution(latency.map(row => row.process.wall_seconds * 1000), samples),
                traced_wall_ms: completeDistribution(traced.map(row => row.process.wall_seconds * 1000), samples),
                outside_trace_ms: completeDistribution(traced.map(row => row.outside_trace_ms!), samples),
                retained_cache_bytes: completeDistribution(latency.map(row => row.cache_bytes), samples),
                output_bytes: completeDistribution(latency.map(row => row.output_bytes), samples),
                traced_resources: Object.fromEntries(resources.map(name => {
                    const available = traced.flatMap(row => row.trace?.[name] ?? []);
                    return [name, available.length === samples ? distribution(available) : { available: available.length }];
                })),
                phase_wall_ms: Object.fromEntries(phaseNames.map(name => [name,
                    completeDistribution(traced.map(row => row.trace!.phases[name].wall_ns / 1e6), samples)])),
            }];
        })),
    ]))]));
}

const diskBytes = (path: string) => files(path).reduce((sum, file) => sum + statSync(file).size, 0);
const executableName = process.platform === "win32" ? "app.exe" : "app";

async function main() {
    const args = cli("bench:incremental-latency --compiler PATH --work NEW_DIR --output NEW_DIR [--samples N] [--runtime-samples N] [--timeout SECONDS] [--compiler-revision REV] [--notes TEXT]", {
        compiler: { type: "string" }, work: { type: "string" }, output: { type: "string" }, samples: { type: "string", default: "5" },
        "runtime-samples": { type: "string", default: "5" }, timeout: { type: "string", default: "120" },
        "compiler-revision": { type: "string" }, notes: { type: "string", default: "" },
    });
    if (!args) return 0;
    const compiler = resolve(args.required("compiler"));
    const output = resolve(args.required("output"));
    const work = resolve(args.required("work"));
    const samples = integer(args.required("samples"));
    const runtimeSamples = integer(args.required("runtime-samples"));
    const timeout = integer(args.required("timeout"));
    if (samples < 1 || runtimeSamples < 1 || timeout < 1 || timeout > 2_147_483) throw new UsageError("samples and timeout must be positive and the timeout must fit the system timer");
    const compilerHash = digest(compiler);
    newDirectory(output);
    newDirectory(work);

    const plain = traceEnvironment(false, false, false);
    for (const name of ["ZEO_CACHE_MAX_BYTES", "ZEO_CACHE_MAX_ENTRIES", "ZEO_NATIVE_JOBS", "ZEO_NATIVE_COMPILE_CHILD"]) delete plain[name];
    if (process.platform === "win32") plain.VSLANG = "1033";
    const rows: TimingRow[] = [];
    const invocations: { label: string; result: Result }[] = [];
    const startup: number[] = [];
    const inputs: Record<string, ReturnType<typeof fixtureInputs>> = {};
    const runtime: { sample: number; profile: string; wall_ms: number; runtime_seconds: number; checksum: number }[] = [];
    const reportPath = join(output, "report.json");
    const cc = nativeCompiler();
    const metadata = {
        schema: "zeo.bench.incremental-latency.v1", created_at: utc(), compiler, compiler_sha256: compilerHash,
        compiler_revision: args.values["compiler-revision"] ?? null, notes: args.required("notes"),
        host: { platform: process.platform, release: release(), arch: process.arch, cpu: cpus()[0]?.model,
            logical_cpus: cpus().length, ram_bytes: totalmem(), node: process.version, native_compiler: cc,
            native_environment: Object.fromEntries(["CL", "_CL_", "CFLAGS", "INCLUDE", "LIB", "CPATH", "SDKROOT"].map(name => [name, plain[name] ?? null])) },
        method: { samples, runtime_samples: runtimeSamples, command_timeout_seconds: timeout, hypotheses,
            parser_size: parserSize, seed, behavior_rounds: behaviorRounds, runtime_rounds: runtimeRounds,
            runtime_checks: "on", float_mode: "strict", linker: "system" },
    };
    let outcome: Record<string, unknown> = { complete: false, summary: null };
    const save = () => writeFileSync(reportPath, JSON.stringify({ ...metadata, ...outcome, inputs, startup_ms: startup, rows, runtime, invocations }, null, 2) + "\n");
    const invoke = async (label: string, command: string[], cwd: string, env = plain, expected?: number) => {
        const logs = join(output, label);
        newDirectory(logs);
        console.error(label);
        const result = await capture(command, logs, timeout, env, cwd,
            expected === 1 ? line => line.startsWith('{"diagnostics":[{') : undefined);
        invocations.push({ label, result });
        if (expected !== undefined) requireExit(result, expected);
        return result;
    };

    try {
        save();
        const tool = await invoke("native-tool", [cc, process.platform === "win32" ? "/Bv" : "--version"], work);
        assert.ok(!tool.timedOut && !tool.interrupted && !tool.launchError && tool.exit !== null, "native tool probe did not complete");
        for (let sample = 1; sample <= samples; sample++) {
            const version = await invoke(`sample-${sample}/startup`, [compiler, "--version"], work, plain, 0);
            assert.match(readFileSync(version.stdout, "utf8"), /^zeo \S+/);
            startup.push(version.wall_seconds * 1000);
            for (const workload of sample % 2 ? workloads : workloads.toReversed()) {
                const label = `sample-${sample}/${workload}`;
                const root = join(work, label);
                const project = latencyFixture(join(root, "project"), workload);
                const target = [project.manifest, "--target", "app", "--diagnostic-format=json"];
                const build = [compiler, "build", ...target, "--runtime-checks", "on", "--float-mode", "strict",
                    "--linker", "system", "--runtime-root", repositoryRoot];
                const check = [compiler, "check", ...target];
                const isolated = (group: string, traced = false): NodeJS.ProcessEnv => ({ ...plain,
                    ZEO_BUILD_TRACE: traced ? "1" : "0", ZEO_BUILD_TRACE_RESOURCES: traced ? "1" : "0",
                    ZEO_TOOLCHAIN_CACHE_DIR: join(root, group, "toolchains") });
                const binary = (group: string) => join(root, group, "image", executableName);
                const logLabel = (name: string) => `${label}/${name}`;
                const execute = async (name: string, path: string, revision: typeof cases[number][1], rounds: number) => {
                    const expected = expectedBehavior(workload, revision, rounds);
                    const env = expected.checksum === null ? plain : runtimeEnvironment(seed, rounds, 0, expected.checksum);
                    const result = await invoke(logLabel(name), [path], root, env, expected.exit);
                    const stdout = readFileSync(result.stdout, "utf8");
                    assert.equal(readFileSync(result.stderr, "utf8"), "", result.stderr);
                    if (expected.checksum === null) {
                        assert.equal(stdout, "", result.stdout);
                        return null;
                    }
                    const value = observation(stdout);
                    assert.equal(value.checksum, expected.checksum, result.stdout);
                    return { ...value, wall_ms: result.wall_seconds * 1000 };
                };

                const clean = new Map<string, Record<Operation, Diagnostic[]>>();
                for (const [scenario, revision] of cases) {
                    if (scenario !== "unchanged") project.writeRevision(revision);
                    inputs[`${label}/${scenario}`] = fixtureInputs(join(root, "project"));
                    for (const lane of sample % 2 ? lanes : lanes.toReversed()) {
                        const traced = lane === "trace";
                        const image = binary(lane);
                        if (scenario === "cold") newDirectory(join(root, lane, "image"));
                        for (const operation of operations) {
                            const cache = join(root, lane, `${operation}-cache`);
                            const command = operation === "check" ? check : [...build, "--profile", "iteration", "-o", image];
                            const options = traced ? ["--explain", ...(operation === "build" ? ["--timings"] : [])] : [];
                            const result = await invoke(logLabel(`${scenario}/${lane}-${operation}`),
                                [...command, "--cache-dir", cache, ...options], root, isolated(lane, traced), 0);
                            const stderr = readFileSync(result.stderr, "utf8");
                            const rawTrace = await readTrace(result.stderr);
                            if (!traced) assert.equal(rawTrace, null, "trace enabled in latency lane");
                            const trace = traced ? validateTrace(rawTrace, operation, true, result.wall_seconds) : null;
                            const timing = trace && operation === "build" ? nativeTimings(stderr) : null;
                            rows.push({ sample, workload, scenario, lane, operation, process: result,
                                diagnostics: diagnostics(stderr, false), cache_bytes: diskBytes(cache),
                                output_bytes: operation === "build" ? diskBytes(join(root, lane, "image")) : 0,
                                trace, outside_trace_ms: trace ? result.wall_seconds * 1000 - trace.critical_path_wall_ns / 1e6 : null,
                                check_stats: trace && operation === "check" ? checkStats(readFileSync(result.stdout, "utf8"), trace) : null,
                                native_counts: timing?.counts ?? null, native_phases_seconds: timing?.phases_seconds ?? null });
                        }
                        await execute(`${scenario}/${lane}-run`, image, revision, behaviorRounds);
                    }
                    let oracle = clean.get(revision);
                    if (!oracle) {
                        const group = `clean-${revision}`;
                        const image = binary(group);
                        newDirectory(join(root, group, "image"));
                        const cleanCheck = await invoke(logLabel(`${group}/check`), [...check, "--no-cache"], root, isolated(group), 0);
                        const cleanBuild = await invoke(logLabel(`${group}/build`),
                            [...build, "--profile", "iteration", "--no-cache", "-o", image], root, isolated(group), 0);
                        oracle = { check: diagnostics(readFileSync(cleanCheck.stderr, "utf8"), false),
                            build: diagnostics(readFileSync(cleanBuild.stderr, "utf8"), false) };
                        await execute(`${group}/run`, image, revision, behaviorRounds);
                        clean.set(revision, oracle);
                    }
                    for (const row of rows.filter(row => row.sample === sample && row.workload === workload && row.scenario === scenario)) {
                        assert.deepEqual(row.diagnostics, oracle[row.operation], `${label}/${scenario}/${row.lane}-${row.operation}`);
                    }
                    save();
                }

                project.writeRevision("invalid");
                inputs[`${label}/rejection`] = fixtureInputs(join(root, "project"));
                const rejected = await invoke(logLabel("rejection/cached"),
                    [...check, "--cache-dir", join(root, "trace", "check-cache"), "--explain"], root, isolated("trace", true), 1);
                validateTrace(await readTrace(rejected.stderr), "check", false, rejected.wall_seconds);
                const rejectedClean = await invoke(logLabel("rejection/clean"), [...check, "--no-cache"], root, isolated("rejection"), 1);
                assert.deepEqual(diagnostics(readFileSync(rejected.stderr, "utf8"), true), diagnostics(readFileSync(rejectedClean.stderr, "utf8"), true));
                for (const result of [rejected, rejectedClean]) {
                    assert.ok(result.first_diagnostic_seconds !== undefined && result.first_diagnostic_seconds <= result.wall_seconds, result.stderr);
                }
                project.writeRevision("original");

                if (workload === "parser" && sample === samples) {
                    newDirectory(join(root, "shipping", "image"));
                    const shipping = await invoke(logLabel("shipping/build"),
                        [...build, "--profile", "shipping", "--no-cache", "-o", binary("shipping")], root, isolated("shipping"), 0);
                    assert.deepEqual(diagnostics(readFileSync(shipping.stderr, "utf8"), false), clean.get("original")!.build);
                    const profiles = [["iteration", binary("latency")], ["shipping", binary("shipping")]] as const;
                    for (const [profile, path] of profiles) await execute(`runtime-prime/${profile}`, path, "original", behaviorRounds);
                    for (let pair = 1; pair <= runtimeSamples; pair++) {
                        for (const [profile, path] of pair % 2 ? profiles : profiles.toReversed()) {
                            const value = await execute(`runtime-${pair}/${profile}`, path, "original", runtimeRounds);
                            assert.ok(value && value.runtime_seconds > 0, "missing in-program runtime");
                            runtime.push({ sample: pair, profile, ...value });
                            save();
                        }
                    }
                }
            }
        }
        assert.equal(digest(compiler), compilerHash, "compiler changed during measurement");
        const summary = summarize(rows, samples);
        const profiles = Object.fromEntries(["iteration", "shipping"].map(profile => [profile,
            completeDistribution(runtime.filter(run => run.profile === profile).map(run => run.runtime_seconds), runtimeSamples)]));
        const runtimeRatio = profiles.iteration.median / profiles.shipping.median;
        const fullRechecks = rows.filter(row => row.check_stats?.some(view => view.prior === "unavailable")).length;
        assert.ok(fullRechecks === 0 || fullRechecks === samples * workloads.length * cases.length, "inconsistent cache availability");
        outcome = { complete: true, summary, definition_cache: fullRechecks ? "unavailable-full-recheck" : "available",
            startup: completeDistribution(startup, samples), runtime_summary: profiles,
            iteration_shipping_runtime_ratio: runtimeRatio, hypothesis_observations: {
                small_warm_check_ms: summary.atomics.unchanged.check.wall_ms.median,
                small_private_build_ms: summary.atomics["private-edit"].build.wall_ms.median,
                parser_private_build_ms: summary.parser["private-edit"].build.wall_ms.median,
                iteration_shipping_runtime_ratio: runtimeRatio,
            } };
        save();
        console.log(`Incremental latency report ${reportPath}`);
        return 0;
    } catch (error) {
        outcome = { complete: false, summary: null, failure: String(error) };
        save();
        throw error;
    }
}

await runCli(import.meta.main, main);
