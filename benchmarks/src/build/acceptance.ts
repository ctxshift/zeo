import { copyFileSync, cpSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import { basename, dirname, extname, join, resolve } from "node:path";
import { verify } from "./corpus.ts";
import type { Frozen, Method, Parameters } from "./corpus.ts";
import { cli, digest, environment, files, median, newDirectory, now, readJson, runCli, utc } from "../shared/harness.ts";
import type { CommandResult } from "../shared/harness.ts";
import { save } from "../shared/report_paths.ts";
import { applyEdits, artifactChanges, inventory, measurementTools, summarize } from "./run.ts";
import type { BuildSample, MeasurementTools } from "./run.ts";
import { observation, oracle, runtimeEnvironment } from "../runtime/runtime.ts";
import type { NativeBuild, Observation } from "../runtime/runtime.ts";
import type { Fixture } from "../../fixtures/generators/source.ts";

type Execution = CommandResult & { expected: number; observation?: Observation; failure?: string };
type RuntimeSample = Execution & { profile: string; variant: number; sample: number; rounds: number };
type ColdSample = { native: NativeBuild; build?: CommandResult; run?: Execution; executable_bytes?: number; failure?: string };

type WorkloadReport = {
    fixture: Fixture; cold: Record<string, ColdSample>; warm: BuildSample[]; runtime: RuntimeSample[];
    warm_unavailable?: string; runtime_unavailable_profiles?: string[]; warm_summary?: ReturnType<typeof summarize>;
};

async function execute(executable: string, seed: number, rounds: number, variant: number, timeout: number,
    expected: number, tools: MeasurementTools, origin?: number): Promise<Execution> {
    const env = runtimeEnvironment(seed, rounds, variant, expected);
    const result: Execution = { ...await tools.command([executable], timeout, env, origin), expected };
    try {
        const value = observation(result.stdout);
        if (result.exit !== 42 || value.checksum !== expected) throw new Error("runtime oracle failed");
        result.observation = value;
    } catch {
        result.failure = "runtime oracle or observation failed";
    }
    return result;
}

function resetCache(cache: string, snapshot: string): void {
    // Only replace the cache inside this run's newly created work directory.
    if (basename(cache) !== "cache" || resolve(dirname(cache)) !== resolve(dirname(snapshot))) {
        throw new Error("cache reset escaped its work directory");
    }
    rmSync(cache, { recursive: true, force: true });
    cpSync(snapshot, cache, { recursive: true });
}

async function warmCases(compiler: string, directory: string, report: WorkloadReport, baseline: { objects: string[]; variant: number },
    method: Method, checkpoint: () => void, tools: MeasurementTools): Promise<void> {
    const source = join(directory, "source"), cache = join(directory, "cache");
    const snapshot = join(directory, "baseline-cache"), executable = join(directory, "app.exe");
    cpSync(cache, snapshot, { recursive: true, force: false, errorOnExist: true });
    const original = files(source).filter(path => extname(path) === ".zeo").map(path => ({ path, content: readFileSync(path) }));
    const restore = () => { for (const { path, content } of original) writeFileSync(path, content); };
    const spec = report.fixture;
    const expected = oracle(spec, method.seed, 1, baseline.variant);
    try {
        for (const scenario of ["unchanged", ...Object.keys(spec.edits)]) {
            for (let sample = 0; sample < method.build_samples; sample++) {
                restore();
                resetCache(cache, snapshot);
                const record: BuildSample = { profile: "iteration", scenario, sample };
                // A diagnostic case may need a successful assertion-bearing baseline.
                if (spec.baseline_edits?.[scenario]) {
                    applyEdits(source, spec.baseline_edits[scenario]);
                    record.prime = await tools.build(compiler, source, executable, cache, "iteration", method.build_timeout_seconds, baseline.objects);
                    if (record.prime.exit !== 0) {
                        record.failure = "assertion-bearing baseline failed";
                        report.warm.push(record);
                        checkpoint();
                        continue;
                    }
                }
                const before = inventory(cache);
                applyEdits(source, spec.edits[scenario] ?? []);
                const started = now();
                record.build = await tools.build(compiler, source, executable, cache, "iteration", method.build_timeout_seconds, baseline.objects);
                const expectedError = spec.expected_errors?.[scenario];
                if (expectedError) {
                    record.expected_error = expectedError;
                    record.diagnostic_seconds = record.build.seconds;
                    if (record.build.exit === null || record.build.exit === 0 || !record.build.stderr.includes(expectedError)) {
                        record.failure = "expected diagnostic missing";
                    }
                } else if (record.build.exit === 0) {
                    const result = await execute(executable, method.seed, 1, baseline.variant,
                        method.runtime_timeout_seconds, expected, tools, started);
                    record.run = result;
                    record.edit_to_launch_seconds = result.origin_to_launch_seconds ?? null;
                    if (result.failure) record.failure = result.failure;
                } else {
                    record.failure = "build failed or timed out";
                }
                record.artifacts = artifactChanges(before, inventory(cache));
                report.warm.push(record);
                checkpoint();
                console.log(`${spec.name} ${scenario} ${sample}: ${record.failure ?? "ok"}`);
            }
        }
    } finally {
        restore();
    }
}

export async function measureWorkload(compiler: string, fixture: string, directory: string, parameters: Parameters,
    method: Method, onCheckpoint?: (report: WorkloadReport) => void, tools = measurementTools): Promise<WorkloadReport> {
    newDirectory(directory);
    const spec = readJson<Fixture>(join(fixture, "fixture.json"));
    const report: WorkloadReport = { fixture: spec, cold: {}, warm: [], runtime: [] };
    const checkpoint = () => {
        save(join(directory, "report.json"), report);
        onCheckpoint?.(report);
    };
    const binaries: Record<string, string> = {};
    let baseline: { objects: string[]; variant: number } | undefined;
    const expected = oracle(spec, method.seed, 1, parameters.variant);
    for (const profile of method.profiles) {
        const work = join(directory, profile), source = join(work, "source");
        newDirectory(work);
        cpSync(fixture, source, { recursive: true, dereference: true });
        const [objects, native] = await tools.nativeObject(work, profile, method.build_timeout_seconds, source);
        const record: ColdSample = { native };
        if (native.exit !== 0) {
            record.failure = "native helper failed";
        } else {
            const executable = join(work, "app.exe");
            const started = now();
            record.build = await tools.build(compiler, source, executable, join(work, "cache"), profile, method.build_timeout_seconds, objects);
            if (record.build.exit !== 0) {
                record.failure = "build failed or timed out";
            } else {
                record.run = await execute(executable, method.seed, 1, parameters.variant,
                    method.runtime_timeout_seconds, expected, tools, started);
                if (record.run.failure) {
                    record.failure = record.run.failure;
                } else {
                    record.executable_bytes = statSync(executable).size;
                    // Preserve the baseline executable across iteration rebuilds.
                    const binary = join(work, "baseline.exe");
                    copyFileSync(executable, binary);
                    binaries[profile] = binary;
                    if (profile === "iteration") baseline = { objects, variant: parameters.variant };
                }
            }
        }
        report.cold[profile] = record;
        checkpoint();
        console.log(`${spec.name} cold ${profile}: ${record.failure ?? "ok"}`);
    }
    if (baseline) {
        await warmCases(compiler, join(directory, "iteration"), report, baseline, method, checkpoint, tools);
    } else {
        report.warm_unavailable = "iteration baseline did not build and pass its oracle";
        checkpoint();
    }
    const variants = [{ variant: parameters.variant, rounds: parameters.rounds }];
    if (parameters.dispatch_rounds !== undefined) {
        const rounds = parameters.dispatch_rounds;
        variants.push(...[0, 1, 2, 3].map(variant => ({ variant, rounds })));
    }
    const runtimeProfiles = ["iteration", "shipping"];
    const available = runtimeProfiles.filter(profile => Object.hasOwn(binaries, profile));
    // The independent oracle stays outside every executable's timed region.
    const checksums = available.length
        ? variants.map(({ variant, rounds }) => oracle(spec, method.seed, rounds, variant)) : [];
    for (let sample = 0; sample < method.runtime_samples; sample++) {
        const profiles = sample % 2 === 0 ? available : available.toReversed();
        for (const [index, { variant, rounds }] of variants.entries()) {
            for (const profile of profiles) {
                const result = await execute(binaries[profile], method.seed, rounds, variant,
                    method.runtime_timeout_seconds, checksums[index], tools);
                report.runtime.push({ ...result, profile, variant, sample, rounds });
                checkpoint();
            }
        }
    }
    report.runtime_unavailable_profiles = runtimeProfiles.filter(profile => !Object.hasOwn(binaries, profile));
    report.warm_summary = summarize(report.warm);
    checkpoint();
    return report;
}

type EvaluationSelection = {
    method: Pick<Method, "build_samples" | "runtime_samples" | "private_edit_budget_seconds" | "runtime_ratio_budget">;
    workloads: Record<string, { parameters: Pick<Parameters, "variant">; weight: number }>;
};
type EvaluationReport = {
    cold: Record<string, { failure?: string }>;
    warm: Pick<BuildSample, "scenario" | "failure" | "edit_to_launch_seconds">[];
    runtime: (Pick<RuntimeSample, "profile" | "variant" | "failure"> & { observation?: Pick<Observation, "runtime_seconds"> })[];
};
type RuntimeResult = {
    profiles: Record<string, { median: number; min: number; max: number }>;
    ratio: number | null;
    pass: boolean;
};

export function evaluate(frozen: EvaluationSelection, reports: Record<string, EvaluationReport>) {
    const method = frozen.method;
    const ratios: { ratio: number | null; weight: number }[] = [];
    const workloads = Object.fromEntries(Object.entries(reports).map(([name, report]) => {
        const selected = frozen.workloads[name];
        const privateSamples = report.warm.filter(record => record.scenario === "private");
        const buildPass = privateSamples.length === method.build_samples && privateSamples.every(record =>
            !record.failure && record.edit_to_launch_seconds != null && record.edit_to_launch_seconds < method.private_edit_budget_seconds);
        const correctnessPass = [...Object.values(report.cold), ...report.warm, ...report.runtime].every(record => !record.failure);
        const runtime: Record<string, RuntimeResult> = {};
        const variants = new Set([selected.parameters.variant, ...(name === "containers" ? [0, 1, 2, 3] : [])]);
        for (const variant of variants) {
            const profiles: RuntimeResult["profiles"] = {};
            for (const profile of ["iteration", "shipping"]) {
                const samples = report.runtime.filter(record => record.variant === variant && record.profile === profile);
                const times = samples.flatMap(record => !record.failure && record.observation ? [record.observation.runtime_seconds] : []);
                const mid = median(times);
                if (times.length === method.runtime_samples && samples.length === times.length && mid !== null) {
                    profiles[profile] = { median: mid, min: Math.min(...times), max: Math.max(...times) };
                }
            }
            const ratio = profiles.iteration && profiles.shipping?.median > 0 ? profiles.iteration.median / profiles.shipping.median : null;
            runtime[variant] = { profiles, ratio, pass: ratio !== null && ratio <= method.runtime_ratio_budget };
            if (variant === selected.parameters.variant) ratios.push({ ratio, weight: selected.weight });
        }
        return [name, { private_edit_pass: buildPass, private_edit_available: Boolean(privateSamples.length), runtime, correctness_pass: correctnessPass }];
    }));
    const complete = ratios.length === Object.keys(frozen.workloads).length;
    return {
        workloads,
        aggregate_runtime_ratio: complete && ratios.every(({ ratio }) => ratio !== null && ratio > 0)
            ? Math.exp(ratios.reduce((total, { ratio, weight }) => total + Math.log(ratio!) * weight, 0)) : null,
        accepted: complete && Object.entries(workloads).every(([name, item]) =>
            item.correctness_pass && item.private_edit_pass && item.runtime[frozen.workloads[name].parameters.variant].pass),
    };
}

export async function measureCorpus(compiler: string, root: string, output: string, header: { frozen: Frozen },
    tools = measurementTools) {
    const frozen = header.frozen;
    const workloads: Record<string, WorkloadReport> = {};
    const report = { ...header, workloads, evaluation: evaluate(frozen, workloads) };
    const path = join(output, "report.json");
    const checkpoint = () => save(path, { ...report, incomplete: true });
    checkpoint();
    for (const [name, workload] of Object.entries(frozen.workloads)) {
        await measureWorkload(compiler, join(root, name), join(output, name), workload.parameters, frozen.method, measured => {
            workloads[name] = measured;
            report.evaluation = evaluate(frozen, workloads);
            checkpoint();
        }, tools);
    }
    save(path, report);
    return report.evaluation;
}

await runCli(import.meta.main, async () => {
    const args = cli("src/build/acceptance.ts --compiler PATH --root PATH --manifest PATH --output PATH --notes TEXT", {
        compiler: { type: "string" }, root: { type: "string" }, manifest: { type: "string" },
        output: { type: "string" }, notes: { type: "string" },
    });
    if (!args) return 0;
    const manifest = args.required("manifest");
    const compiler = resolve(args.required("compiler")), root = resolve(args.required("root"));
    const output = resolve(args.required("output")), notes = args.required("notes");
    const frozen = readJson<Frozen>(manifest);
    verify(frozen, root, compiler);
    newDirectory(output);
    const header = { frozen, manifest_sha256: digest(manifest), started_utc: utc(), environment: await environment(compiler, notes) };
    const evaluation = await measureCorpus(compiler, root, output, header);
    return Number(!evaluation.accepted);
});
