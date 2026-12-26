import { existsSync, statSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import {
    build, cli, command, digest, environment, integer, median, msvcStyle, nativeCompiler,
    newDirectory, readJson, runCli, sourceScale, UsageError,
} from "../shared/harness.ts";
import type { CommandResult } from "../shared/harness.ts";
import { fixtureRoot } from "../shared/paths.ts";
import { dumps } from "../shared/report_paths.ts";
import type { Fixture } from "../../fixtures/generators/source.ts";

const nativeFixture = join(fixtureRoot, "runtime");

type OracleSpec = Pick<Fixture, "name" | "modules" | "size">;

export const signed = (value: number) => value | 0;
const sum = (values: number[]) => values.reduce((total, value) => signed(total + value), 0);

// The native fixtures accumulate signed 32-bit results. Keep each step in
// that ring so even a full cycle multiplied by many rounds stays exact.
function repeatCycle(cycle: number[], seed: number, rounds: number): number {
    let total = Math.imul(sum(cycle), Math.floor(rounds / cycle.length));
    for (let round = 0; round < rounds % cycle.length; round++) {
        total = signed(total + cycle[(seed + round) % cycle.length]);
    }
    return total;
}

export function oracle(spec: OracleSpec, seed: number, rounds: number, variant = 0): number {
    const { modules, size } = spec;
    if (spec.name === "vm") {
        // Evaluate the programs algebraically, independently of bytecode dispatch.
        const coefficients = Array.from({ length: modules }, (_, module) => {
            let multiplier = 1, offset = module % 127;
            for (let step = 0; step < size; step++) {
                const factor = 3 + 2 * ((module + step) % 7);
                const constant = 1 + (module * 7 + step * 3) % 97;
                multiplier = Math.imul(multiplier, factor);
                offset = signed(Math.imul(offset, factor) + constant);
            }
            return { multiplier, offset };
        });
        const cycle = Array.from({ length: 1000 }, (_, value) =>
            sum(coefficients.map(({ multiplier, offset }) => Math.imul(multiplier, value) + offset)));
        return repeatCycle(cycle, seed, rounds);
    }
    if (spec.name === "services") {
        // Compose the affine generator independently of the timed CPU loop.
        let multiplier = 1, offset = 0;
        for (let step = 0; step < size; step++) {
            multiplier = Math.imul(multiplier, 1664525);
            offset = signed(Math.imul(offset, 1664525) + 1013904223);
        }
        const cycle = Array.from({ length: 1000 }, (_, value) => {
            let total = 0;
            for (let module = 0; module < modules; module++) {
                const request = value + module;
                const cpu = Math.imul(multiplier, request) + Math.imul(multiplier, request + 1) + 2 * offset;
                total = signed(total + request + value % 2 + 181 + value % 10 + cpu);
            }
            return total;
        });
        return repeatCycle(cycle, seed, rounds);
    }
    if (spec.name === "parser") {
        let base = 0;
        for (let module = 0; module < modules; module++) {
            for (let index = 0; index < size; index++) base += (module * 17 + index * 13) % 65536;
        }
        const digits = repeatCycle([0, 1, 2, 3, 4, 5, 6, 7, 8, 9], seed, rounds);
        return signed(Math.imul(base, rounds) + Math.imul(modules, digits));
    }
    if (spec.name === "containers") {
        function packet(value: number, module: number): number {
            let total = 0;
            for (let field = 0; field < size; field++) {
                const item = value % 1000 + module + field;
                for (let byte = 0; byte < 4; byte++) total = signed(total * 31 + ((item >>> (byte * 8)) & 255));
            }
            return total;
        }
        const cycle = Array.from({ length: 1000 }, (_, value) => {
            let total = 0;
            for (let module = 0; module < modules; module++) {
                total = signed(total + (variant === 4 ? packet(value, module) + packet(value + 1, module)
                    : value + module + value % 2));
            }
            return total;
        });
        return repeatCycle(cycle, seed, rounds);
    }
    throw new Error("unknown workload oracle");
}

export function runtimeEnvironment(seed: number, rounds: number, variant: number, expected: number): NodeJS.ProcessEnv {
    return {
        ...process.env, ZEO_BENCH_SEED: String(seed), ZEO_BENCH_ROUNDS: String(rounds),
        ZEO_BENCH_VARIANT: String(variant), ZEO_BENCH_EXPECTED: String(expected),
    };
}

export type NativeBuild = { exit: number | null; commands: (CommandResult & { source_sha256: string })[] };

export async function nativeObject(directory: string, profile: string, timeout = 300, fixture?: string): Promise<[string[], NativeBuild]> {
    const compiler = nativeCompiler(), msvc = msvcStyle(compiler);
    const flags = msvc ? ["/nologo", "/std:c11", "/O2", "/fp:strict", "/c"]
        : ["-std=c11", "-O2", "-fno-fast-math", "-ffp-contract=off", "-c"];
    if (profile === "shipping") flags.push(msvc ? "/GL" : "-flto");
    const sources = [join(nativeFixture, "native.c"), join(nativeFixture, "manual.c")];
    if (fixture && existsSync(join(fixture, "baseline.c"))) sources.push(join(fixture, "baseline.c"));
    const objects: string[] = [], commands: NativeBuild["commands"] = [];
    for (const [index, source] of sources.entries()) {
        const output = join(directory, `native${index}.${msvc ? "obj" : "o"}`);
        const args = msvc ? [compiler, ...flags, `/I${nativeFixture}`, source, `/Fo${output}`]
            : [compiler, ...flags, "-I", nativeFixture, source, "-o", output];
        const result = await command(args, timeout);
        commands.push({ ...result, command: args, source_sha256: digest(source) });
        if (result.exit !== 0) return [objects, { exit: result.exit, commands }];
        objects.push(output);
    }
    return [objects, { exit: 0, commands }];
}

export type Observation = { checksum: number; runtime_seconds: number };

export function observation(stdout: string): Observation {
    const value = JSON.parse(stdout) as Observation | null;
    if (!value || !Number.isInteger(value.checksum) || !Number.isFinite(value.runtime_seconds) || value.runtime_seconds < 0) {
        throw new Error("invalid runtime observation");
    }
    return value;
}

type RuntimeSample = CommandResult & { variant: number; observation?: Observation };
type RuntimeProfile = {
    native_build: NativeBuild; build?: CommandResult; runs: RuntimeSample[]; failure?: string;
    executable_bytes?: number; variant_medians?: Record<string, number | null>; median_seconds?: number | null;
};

export async function measure(compiler: string, fixture: string, output: string, profiles: string[],
    samples: number, rounds: number, seed: number, timeout: number, variants = [0]) {
    const spec = readJson<Fixture>(join(fixture, "fixture.json"));
    if (!variants.length) variants = [0];
    const expected = Object.fromEntries(variants.map(variant => [variant, oracle(spec, seed, rounds, variant)]));
    const results: Record<string, RuntimeProfile> = {};
    const report = {
        fixture: spec, scale: sourceScale(fixture), seed, rounds, expected,
        native_sha256: Object.fromEntries(["native.c", "manual.c", "manual.h"].map(name => [name, digest(join(nativeFixture, name))])),
        profiles: results,
    };
    for (const profile of profiles) {
        const directory = join(output, profile);
        newDirectory(directory);
        const [native, nativeBuild] = await nativeObject(directory, profile, timeout, fixture);
        const result: RuntimeProfile = results[profile] = { native_build: nativeBuild, runs: [] };
        if (nativeBuild.exit !== 0) {
            result.failure = "native helper build failed or timed out";
            continue;
        }
        const executable = join(directory, "app.exe");
        result.build = await build(compiler, fixture, executable, join(directory, "cache"), profile, timeout, native);
        if (result.build.exit !== 0) {
            result.failure = "build failed or timed out";
            continue;
        }
        result.executable_bytes = statSync(executable).size;
        for (let sample = 0; sample < samples; sample++) {
            for (const variant of variants) {
                const env = runtimeEnvironment(seed, rounds, variant, expected[variant]);
                const record: RuntimeSample = { ...await command([executable], timeout, env), variant };
                if (record.exit !== 42) {
                    result.failure = "runtime oracle failed";
                } else {
                    try {
                        record.observation = observation(record.stdout);
                        if (record.observation.checksum !== expected[variant]) result.failure = "checksum mismatch";
                    } catch {
                        result.failure = "invalid runtime observation";
                    }
                }
                result.runs.push(record);
            }
        }
        result.variant_medians = Object.fromEntries(variants.map(variant => [
            variant, median(result.runs.flatMap(run => run.variant === variant && run.observation ? [run.observation.runtime_seconds] : [])),
        ]));
        result.median_seconds = result.variant_medians[variants[0]];
        console.log(`${spec.name} ${profile}: ${result.failure ?? result.median_seconds}`);
    }
    return report;
}

await runCli(import.meta.main, async () => {
    const args = cli("src/runtime/runtime.ts --compiler PATH --fixture PATH --output PATH --notes TEXT [--rounds N] [--seed N] [--samples N] [--profiles PROFILE ...] [--variants N ...] [--timeout SECONDS]", {
        compiler: { type: "string" }, fixture: { type: "string" }, output: { type: "string" }, notes: { type: "string" },
        rounds: { type: "string", default: "10000" }, seed: { type: "string", default: "7" },
        samples: { type: "string", default: "3" }, timeout: { type: "string", default: "300" },
        profiles: { type: "string", multiple: true }, variants: { type: "string", multiple: true },
    });
    if (!args) return 0;
    const compiler = resolve(args.required("compiler")), fixture = resolve(args.required("fixture"));
    const output = resolve(args.required("output")), notes = args.required("notes");
    const samples = integer(args.values.samples!), seed = integer(args.values.seed!), rounds = integer(args.values.rounds!);
    const timeout = integer(args.values.timeout!), variants = args.list("variants", ["0"]).map(integer);
    const profiles = args.list("profiles", ["iteration", "shipping"]);
    if (seed < 0 || seed > 1000 || rounds < 1 || rounds > 100000000 || samples < 1) {
        throw new UsageError("invalid seed, rounds, or sample count");
    }
    if (timeout < 1) throw new UsageError("timeout must be positive");
    newDirectory(output);
    const host = await environment(compiler, notes);
    const report = await measure(compiler, fixture, output, profiles, samples, rounds, seed, timeout, variants);
    writeFileSync(join(output, "report.json"), dumps({ environment: host, ...report }));
    return Number(Object.values(report.profiles).some(item => item.failure));
});
