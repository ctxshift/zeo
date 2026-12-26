import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { extname, join } from "node:path";
import { isDeepStrictEqual } from "node:util";
import { generate, sourceFormat } from "../../fixtures/generators/generate.ts";
import type { Workload } from "../../fixtures/generators/generate.ts";
import { cli, digest, files, lineCount, newDirectory, readJson, relativePath, root, runCli, sourceScale, UsageError, utc } from "../shared/harness.ts";
import { benchmarkInputs, inputSchema, legacyBenchmarkInputs } from "../shared/input_identity.ts";
import { fixtureRoot } from "../shared/paths.ts";
import { archivedZeo } from "../../fixtures/generators/source.ts";
import type { SourceFormat } from "../../fixtures/generators/source.ts";

export { benchmarkInputs as inputs };

export type Parameters = { modules: number; size: number; rounds: number; variant: number; dispatch_rounds?: number };

export const workloads: Record<Workload, Parameters> = {
    parser: { modules: 254, size: 16, rounds: 10000, variant: 0 },
    containers: { modules: 80, size: 16, rounds: 1000, variant: 4, dispatch_rounds: 1000000 },
    services: { modules: 100, size: 1024, rounds: 20, variant: 0 },
    vm: { modules: 150, size: 48, rounds: 1000, variant: 0 },
};

type FrozenWorkload = {
    parameters: Parameters;
    weight: number;
    scale: ReturnType<typeof sourceScale>;
    fixture_sha256: string;
    auxiliary_sha256: Record<string, string>;
    handwritten_template_lines: number;
};

function auxiliaryInputs(fixture: string): Record<string, string> {
    return Object.fromEntries(files(fixture).filter(path => extname(path) !== ".zeo")
        .map(path => [relativePath(fixture, path), digest(path)]));
}

export function materialize(directory: string, selected: Partial<Record<Workload, Parameters>> = workloads,
    format: SourceFormat = "current"): Record<string, FrozenWorkload> {
    newDirectory(directory);
    return Object.fromEntries(Object.entries(selected).map(([name, parameters]) => {
        const fixture = join(directory, name);
        const spec = generate(name as Workload, fixture, parameters.modules, parameters.size, format);
        const templateLines = spec.handwritten_templates.reduce((lines, path) => {
            const source = readFileSync(join(fixtureRoot, path), "utf8").replaceAll("\r\n", "\n");
            return lines + lineCount(format === "archived" ? archivedZeo(source) : source);
        }, 0);
        return [name, {
            parameters, weight: 0.25, scale: sourceScale(fixture), fixture_sha256: digest(join(fixture, "fixture.json")),
            auxiliary_sha256: auxiliaryInputs(fixture),
            handwritten_template_lines: templateLines,
        }];
    }));
}

const method = {
    seed: 7, build_samples: 3, runtime_samples: 5, build_timeout_seconds: 120,
    runtime_timeout_seconds: 60, profiles: ["debug", "iteration", "shipping"],
    runtime_checks: "on", private_edit_budget_seconds: 2, runtime_ratio_budget: 1.05,
    private_acceptance: "every measured sample of every workload must launch in under 2 seconds",
    runtime_acceptance: "each workload median iteration/shipping ratio must be <=1.05; aggregate is weighted geometric mean, never substitutes for per-workload checks",
    missing_data: "unavailable, never imputed or treated as passing",
    statistics: "one cold build per profile; three independent baseline-cache edit samples; five runtime samples, median and min/max; no confidence or population claim",
};

export type Method = typeof method;
export type Frozen = Omit<ReturnType<typeof freeze>, "input_schema"> & { input_schema?: number };

export function freeze(directory: string, compiler: string, selected: Partial<Record<Workload, Parameters>> = workloads,
    format: SourceFormat = "current") {
    const generated = materialize(directory, selected, format);
    const sizes = Object.values(generated);
    return {
        schema: 1, frozen_utc: utc(), compiler_sha256: digest(compiler), input_schema: inputSchema, input_sha256: benchmarkInputs(),
        workloads: generated, aggregate: {
            files: sizes.reduce((total, workload) => total + workload.scale.files, 0),
            generated_zeo_lines: sizes.reduce((total, workload) => total + workload.scale.lines, 0),
        }, method,
    };
}

export function verify(frozen: Frozen, directory: string, compiler: string): void {
    const version = frozen.input_schema === undefined ? 1 : frozen.input_schema;
    if (version !== 1 && version !== inputSchema) throw new Error(`unsupported benchmark input schema: ${version}`);
    const inputs = version === 1 ? legacyBenchmarkInputs : benchmarkInputs;
    if (frozen.compiler_sha256 !== digest(compiler) || !isDeepStrictEqual(frozen.input_sha256, inputs())) {
        throw new Error("compiler or benchmark implementation differs from frozen inputs");
    }
    for (const [name, workload] of Object.entries(frozen.workloads)) {
        const fixture = join(directory, name);
        if (!isDeepStrictEqual(sourceScale(fixture), workload.scale) || digest(join(fixture, "fixture.json")) !== workload.fixture_sha256) {
            throw new Error(`frozen source changed: ${name}`);
        }
        if (!isDeepStrictEqual(auxiliaryInputs(fixture), workload.auxiliary_sha256)) {
            throw new Error(`frozen auxiliary source changed: ${name}`);
        }
    }
}

await runCli(import.meta.main, async () => {
    const args = cli("src/build/corpus.ts --root PATH --compiler PATH --manifest PATH [--verify] [--source-format current|archived]", {
        root: { type: "string" }, compiler: { type: "string" }, manifest: { type: "string" }, verify: { type: "boolean" },
        "source-format": { type: "string", default: "current" },
    });
    if (!args) return 0;
    const directory = args.required("root"), compiler = args.required("compiler"), manifest = args.required("manifest");
    const format = sourceFormat(args.values["source-format"]!);
    if (args.flags.has("verify")) {
        verify(readJson<Frozen>(manifest), directory, compiler);
    } else {
        if (existsSync(manifest)) throw new UsageError("manifest already exists");
        const frozen = freeze(directory, compiler, workloads, format);
        writeFileSync(manifest, JSON.stringify(frozen, null, 2) + "\n", { flag: "wx" });
        console.log(frozen.aggregate);
    }
    return 0;
});
