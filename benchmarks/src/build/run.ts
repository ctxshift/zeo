import { cpSync, readFileSync, writeFileSync } from "node:fs";
import { extname, join, resolve } from "node:path";
import {
    build, cli, command, digest, environment, files, integer, median, newDirectory, now,
    readJson, relativePath, root, runCli, sourceScale, UsageError, utc,
} from "../shared/harness.ts";
import type { CommandResult } from "../shared/harness.ts";
import { save } from "../shared/report_paths.ts";
import { nativeObject, oracle, runtimeEnvironment } from "../runtime/runtime.ts";
import type { NativeBuild } from "../runtime/runtime.ts";
import type { Edit, Fixture } from "../../fixtures/generators/source.ts";

export function inventory(directory: string): Record<string, string> {
    const extensions = new Set([".c", ".obj", ".o", ".exe", ".bin", ".json"]);
    return Object.fromEntries(files(directory).filter(path => extensions.has(extname(path)))
        .map(path => [relativePath(directory, path), digest(path)]));
}

export function artifactChanges(before: Record<string, string>, after: Record<string, string>) {
    const shared = Object.keys(before).filter(key => Object.hasOwn(after, key));
    const changed = shared.filter(key => before[key] !== after[key]).sort();
    return {
        added: Object.keys(after).filter(key => !Object.hasOwn(before, key)).sort(),
        changed, removed: Object.keys(before).filter(key => !Object.hasOwn(after, key)).sort(),
        unchanged_count: shared.length - changed.length,
    };
}

export function applyEdits(source: string, patches: Edit[]): void {
    for (const patch of patches) {
        const path = join(source, patch.file);
        const content = readFileSync(path, "utf8").replaceAll("\r\n", "\n");
        const pieces = content.split(patch.before);
        if (!patch.before || pieces.length - 1 !== (patch.count ?? 1)) {
            throw new Error(`edit match count differs: ${JSON.stringify(patch)}`);
        }
        writeFileSync(path, pieces.join(patch.after));
    }
}

export type BuildSample = {
    profile: string;
    scenario: string;
    sample?: number;
    prime?: CommandResult;
    build?: CommandResult;
    run?: CommandResult;
    native_build?: NativeBuild;
    expected_error?: string;
    diagnostic_seconds?: number;
    edit_to_launch_seconds?: number | null;
    failure?: string;
    artifacts?: ReturnType<typeof artifactChanges>;
};

export type MeasurementTools = { build: typeof build; command: typeof command; nativeObject: typeof nativeObject };
export const measurementTools: MeasurementTools = { build, command, nativeObject };

type MeasureOptions = {
    cases?: string[];
    variant?: number;
    timings?: boolean;
    primeCompiler?: string;
    checkpoint?: (record: BuildSample) => void;
    tools?: MeasurementTools;
};

export async function measure(compiler: string, fixture: string, work: string, profiles: string[],
    samples: number, timeout: number, options: MeasureOptions = {}): Promise<BuildSample[]> {
    const selected = selectFixture(fixture, options.cases, options.variant ?? 0);
    return measureFixture(compiler, fixture, work, profiles, samples, timeout, selected, options);
}

function selectFixture(fixture: string, cases: string[] | undefined, variant: number) {
    const spec = readJson<Fixture>(join(fixture, "fixture.json"));
    const scenarios = ["cold", "unchanged", ...Object.keys(spec.edits)];
    if (cases?.some(scenario => !scenarios.includes(scenario))) throw new UsageError("unknown edit case for this fixture");
    if (!Object.hasOwn(spec.variants ?? { "0": "default" }, variant)) throw new UsageError("unknown runtime variant for this fixture");
    return { spec, scenarios: cases?.length ? cases : scenarios };
}

async function measureFixture(compiler: string, fixture: string, work: string, profiles: string[], samples: number,
    timeout: number, { spec, scenarios }: ReturnType<typeof selectFixture>, options: MeasureOptions): Promise<BuildSample[]> {
    const { variant = 0, timings = true, primeCompiler = compiler, checkpoint, tools = measurementTools } = options;
    const records: BuildSample[] = [];
    const completed = (record: BuildSample) => {
        records.push(record);
        checkpoint?.(record);
        console.log(`${spec.name} ${record.profile} ${record.scenario} ${record.sample}: ${record.failure ?? "ok"}`);
    };
    for (const profile of profiles) {
        for (const scenario of scenarios) {
            for (let sample = 0; sample < samples; sample++) {
                const directory = join(work, profile, scenario, String(sample));
                const source = join(directory, "source"), cache = join(directory, "cache"), output = join(directory, "app.exe");
                cpSync(fixture, source, { recursive: true, dereference: true, force: false, errorOnExist: true });
                applyEdits(source, spec.baseline_edits?.[scenario] ?? []);
                const record: BuildSample = { profile, scenario, sample };
                let linkInputs: string[] = [], env: NodeJS.ProcessEnv | undefined;
                if (spec.native) {
                    [linkInputs, record.native_build] = await tools.nativeObject(directory, profile, timeout, source);
                    if (record.native_build.exit !== 0) {
                        record.failure = "native helper build failed or timed out";
                        completed(record);
                        continue;
                    }
                    env = runtimeEnvironment(7, 1, variant, oracle(spec, 7, 1, variant));
                }
                if (scenario !== "cold") {
                    record.prime = await tools.build(primeCompiler, source, output, cache, profile, timeout, linkInputs, timings);
                    if (record.prime.exit !== 0) {
                        record.failure = "baseline build failed";
                        completed(record);
                        continue;
                    }
                }
                const before = inventory(cache);
                applyEdits(source, spec.edits[scenario] ?? []);
                const started = now();
                record.build = await tools.build(compiler, source, output, cache, profile, timeout, linkInputs, timings);
                const expectedError = spec.expected_errors?.[scenario];
                if (expectedError) {
                    record.expected_error = expectedError;
                    record.diagnostic_seconds = record.build.seconds;
                    if (record.build.exit === null || record.build.exit === 0 || !record.build.stderr.includes(expectedError)) {
                        record.failure = "expected diagnostic missing";
                    }
                } else if (record.build.exit === 0) {
                    record.run = await tools.command([output], timeout, env, started);
                    record.edit_to_launch_seconds = record.run.origin_to_launch_seconds ?? null;
                    if (record.run.exit !== spec.expected_exit) record.failure = "output oracle failed";
                } else {
                    record.failure = "build failed or timed out";
                }
                record.artifacts = artifactChanges(before, inventory(cache));
                completed(record);
            }
        }
    }
    return records;
}

export function summarize(records: BuildSample[]) {
    const groups = Map.groupBy(records, record => `${record.profile}/${record.scenario}`);
    return Object.fromEntries([...groups.keys()].sort().map(key => {
        const selected = groups.get(key)!;
        const times = selected.flatMap(record => !record.failure && record.edit_to_launch_seconds != null
            ? [record.edit_to_launch_seconds] : []);
        const diagnostics = selected.filter(record => record.expected_error && !record.failure).length;
        return [key, {
            successes: times.length, diagnostics, failures: selected.length - times.length - diagnostics,
            median_seconds: median(times), max_seconds: times.length ? Math.max(...times) : null,
        }];
    }));
}

await runCli(import.meta.main, async () => {
    const args = cli("src/build/run.ts --compiler PATH --output PATH --notes TEXT [--prime-compiler PATH] [--fixture PATH] [--samples N] [--profiles PROFILE ...] [--cases CASE ...] [--timeout SECONDS] [--variant N] [--timings on|off]", {
        compiler: { type: "string" }, "prime-compiler": { type: "string" }, fixture: { type: "string", default: join(root, "fixtures/build") },
        output: { type: "string" }, notes: { type: "string" }, samples: { type: "string", default: "3" },
        profiles: { type: "string", multiple: true }, cases: { type: "string", multiple: true },
        timeout: { type: "string", default: "300" }, variant: { type: "string", default: "0" },
        timings: { type: "string", default: "on" },
    });
    if (!args) return 0;
    const samples = integer(args.values.samples!), timeout = integer(args.values.timeout!);
    if (samples < 1 || timeout < 1) throw new UsageError("samples and timeout must be positive");
    const timings = args.values.timings;
    if (timings !== "on" && timings !== "off") throw new UsageError("--timings requires on or off");
    const compiler = resolve(args.required("compiler")), fixture = resolve(args.required("fixture"));
    const output = resolve(args.required("output")), notes = args.required("notes");
    const primeCompiler = resolve(args.values["prime-compiler"] ?? compiler), variant = integer(args.values.variant!);
    const selected = selectFixture(fixture, args.list("cases"), variant);
    newDirectory(output);
    const startedUtc = utc();
    const records: BuildSample[] = [];
    const report = {
        schema: 1, started_utc: startedUtc, environment: await environment(compiler, notes), scale: sourceScale(fixture),
        method: "new compiler process per build; independently primed warm caches; cold means empty Zeo cache, not cold OS cache; implicit checks on",
        prime_compiler: { path: primeCompiler, sha256: digest(primeCompiler) },
        compiler_timings: timings, variant, records, summary: summarize(records),
    };
    const reportPath = join(output, "report.json");
    const profiles = args.list("profiles", ["debug", "iteration", "shipping"]);
    await measureFixture(compiler, fixture, join(output, "work"), profiles, samples, timeout, selected, {
        variant, timings: timings === "on", primeCompiler,
        checkpoint(record) {
            records.push(record);
            report.summary = summarize(records);
            save(reportPath, report);
        },
    });
    return Number(records.some(record => record.failure));
});
