import { mkdirSync, readFileSync, statSync, writeFileSync } from "node:fs";
import { homedir, machine } from "node:os";
import { join, resolve } from "node:path";
import { cli, digest, median, newDirectory, readJson } from "../shared/harness.ts";
import { measuredCommand } from "../shared/process_memory.ts";
import { save } from "../shared/report_paths.ts";
import { checked, countOption, host, outputOptions, requireExit, windows } from "../shared/specialty.ts";

export const profiles = ["iteration", "shipping"] as const;
export const names = ["zeo", "c"] as const;
export type Toolchain = Record<"sdk" | "bindgen" | "runtime" | "validator", { path: string }> & { sysroot: string };

export function toolchain(): Toolchain {
    const override = process.env.ZEO_WASM_TOOLCHAIN_DIR;
    const root = override || (windows
        ? join(process.env.LOCALAPPDATA ?? join(homedir(), "AppData/Local"), "Zeo/toolchains/wasm32-wasip3")
        : join(process.env.XDG_CACHE_HOME || join(homedir(), ".cache"), "zeo/toolchains/wasm32-wasip3"));
    return readJson(join(root, "selection.json"));
}

export async function run(args: string[], cwd: string, expected?: string): Promise<number> {
    const result = await checked(args, { cwd });
    if (expected !== undefined && normalizeOutput(result.stdout) !== expected) {
        throw new Error(`${JSON.stringify(args)}: unexpected output ${JSON.stringify(result.stdout)}`);
    }
    return result.seconds;
}

const normalizeOutput = (text: string) => text.replace(/\r\n/g, "\n");

export function replaceOnce(path: string, before: string, after: string): void {
    const parts = readFileSync(path, "utf8").split(before);
    if (parts.length !== 2) throw new Error(`fixture edit no longer matches ${path}`);
    writeFileSync(path, parts.join(after));
}

export async function validate(tools: Toolchain, artifact: string, work: string, expectedExport: string) {
    await run([tools.validator.path, "validate", artifact], work);
    const inspected = await checked([tools.validator.path, "component", "wit", artifact], { cwd: work });
    if (!inspected.stdout.includes(expectedExport)) throw new Error(`${artifact} lacks ${expectedExport}`);
}

export async function measureArtifact(artifact: string, runtime: string[], work: string, launches: number, expected: string) {
    const startup: number[] = [];
    for (let index = 0; index < launches; index++) startup.push(await run(runtime, work, expected));
    const memory = requireExit(await measuredCommand(runtime, work), runtime);
    if (normalizeOutput(memory.stdout) !== expected) throw new Error(`peak run returned unexpected output: ${memory.stdout}`);
    return { bytes: statSync(artifact).size, sha256: digest(artifact), startup_seconds: startup, peak_kib: memory.peak_kib };
}

export type Sample = {
    profile: string;
    commands: Record<string, string[]>;
    zeo_cold_seconds: number; c_cold_seconds: number; c_generate_seconds?: number;
    zeo_unchanged_seconds: number; c_rebuild_seconds: number; zeo_edit_seconds: number; c_edit_seconds: number;
    artifacts: Record<typeof names[number], Awaited<ReturnType<typeof measureArtifact>>>;
};

export const basicOptions = { ...outputOptions, samples: countOption(3) };
export function config(args: NonNullable<ReturnType<typeof cli>>) {
    return { compiler: resolve(args.required("compiler")), output: resolve(args.required("output")),
        notes: args.required("notes"), samples: Number(args.required("samples")) };
}

export async function componentBenchmark(settings: ReturnType<typeof config>, fixture: string, inputs: string[],
    method: string, sourceProject: (directory: string) => void,
    sample: (tools: Toolchain, seed: string, work: string, profile: string) => Promise<Sample>,
    extra: Record<string, unknown> = {}): Promise<number> {
    const { compiler, output, notes, samples } = settings;
    const tools = toolchain();
    newDirectory(output);
    const report = {
        schema: 1, host: host(), machine: machine(), notes, ...extra, compiler: { path: compiler, sha256: digest(compiler) },
        toolchain: tools, fixture_sha256: Object.fromEntries(inputs.map(name => [name, digest(join(fixture, name))])),
        method, samples: [] as Sample[], lock_sha256: undefined as string | undefined,
        summary: undefined as Record<string, Record<string, number | null>> | undefined, failure: undefined as string | undefined,
    };
    try {
        await run([compiler, "doctor", "wasm"], output);
        const seed = join(output, "seed");
        sourceProject(seed);
        await run([compiler, "fetch", "package.toml"], seed);
        report.lock_sha256 = digest(join(seed, "package.lock"));
        for (const profile of profiles) {
            for (let index = 0; index < samples; index++) {
                const work = join(output, "work", profile, String(index));
                mkdirSync(work, { recursive: true });
                const row = await sample(tools, seed, work, profile);
                report.samples.push(row);
                console.log(`${profile} sample ${index}: Zeo cold ${row.zeo_cold_seconds.toFixed(3)}s, C cold ${row.c_cold_seconds.toFixed(3)}s`);
            }
        }
        report.summary = Object.fromEntries(profiles.map(profile => {
            const rows = report.samples.filter(row => row.profile === profile);
            const summary: Record<string, number | null> = {};
            for (const key of ["zeo_cold_seconds", "c_cold_seconds", "c_generate_seconds", "zeo_unchanged_seconds",
                "c_rebuild_seconds", "zeo_edit_seconds", "c_edit_seconds"] as const) {
                const values = rows.map(row => row[key]).filter(row => typeof row === "number");
                if (values.length) summary[key] = median(values);
            }
            for (const name of names) {
                summary[name + "_bytes"] = median(rows.map(row => row.artifacts[name].bytes));
                summary[name + "_startup_seconds"] = median(rows.flatMap(row => row.artifacts[name].startup_seconds));
                summary[name + "_peak_kib"] = median(rows.map(row => row.artifacts[name].peak_kib));
            }
            return [profile, summary];
        }));
    } catch (error) {
        report.failure = error instanceof Error ? error.message : String(error);
        console.error(report.failure);
    }
    save(join(output, "report.json"), report);
    return Number(report.failure !== undefined);
}
