import { writeFileSync } from "node:fs";
import { join, resolve, basename, extname } from "node:path";
import { cli, command, digest, median, nativeCompiler, newDirectory, runCli, sha256 } from "../shared/harness.ts";
import { save } from "../shared/report_paths.ts";
import { countOption, durationOption, exeSuffix, host, outputOptions, requireExit, timings, writeText } from "../shared/specialty.ts";
import type { Timings } from "../shared/specialty.ts";

const counts = [1, 10, 50, 100];
const manifest = `manifest-version = 1
[package]
name = 'warm-curve'
version = '0.1.0'
source-root = 'src'
[targets.app]
kind = 'executable'
root-module = 'app'
`;

function fixture(root: string, count: number) {
    const names = Array.from({ length: count }, (_, index) => "unit" + index);
    const paths = {
        "package.toml": manifest,
        ...Object.fromEntries(names.map(name => [`src/${name}/${name}.zeo`, "pub fn value() -> i32 { return 0; }\n"])),
        "src/app/main.zeo": names.map(name => `use ${name};\n`).join("")
            + `fn main() -> i32 { return ${["42", ...names.map(name => name + ".value()")].join(" + ")}; }\n`,
    };
    for (const [path, source] of Object.entries(paths)) writeText(join(root, path), source);
    return Object.fromEntries(Object.entries(paths).map(([path, source]) => [path, sha256(source)]));
}

function checkWarm(counts: Timings["counts"], units: number, apple: boolean): void {
    if (counts.compiled_objects || counts.reused_objects !== units) {
        throw new Error(`expected reuse of ${units} compiled objects, got ${JSON.stringify(counts)}`);
    }
    if (apple && (counts.native_toolchain_probe_hits !== 1 || counts.links !== 0 || counts.reused_links !== 1)) {
        throw new Error(`expected one Apple probe hit and linked image reuse, got ${JSON.stringify(counts)}`);
    }
}

await runCli(import.meta.main, async () => {
    const args = cli("src/build/native_warm_curve.ts --compiler PATH --output DIR --notes TEXT [--samples N] [--timeout SECONDS] [--require-apple-reuse]", {
        ...outputOptions, samples: countOption(10, 3), timeout: durationOption(240), "require-apple-reuse": { type: "boolean" },
    });
    if (!args) return 0;
    const samples = Number(args.required("samples")), timeout = Number(args.required("timeout"));
    const compiler = resolve(args.required("compiler")), output = resolve(args.required("output")), notes = args.required("notes");
    const apple = args.flags.has("require-apple-reuse");
    newDirectory(output);
    const reportPath = join(output, "summary.json");
    const report = {
        schema: "zeo.native-warm-curve.v1", compiler, compiler_sha256: digest(compiler), host: host(),
        profile: "iteration", runtime_checks: "on", notes, require_apple_reuse: apple,
        cases: {} as Record<string, unknown>, build_info: undefined as string | undefined,
        native_toolchain: undefined as unknown, error: undefined as string | undefined,
    };
    const invoke = (args: string[], cwd: string) => command(args, timeout, undefined, undefined, { cwd });
    try {
        const info = [compiler, "--build-info"];
        report.build_info = requireExit(await invoke(info, output), info).stdout;
        const cc = nativeCompiler(), version = [cc, basename(cc, extname(cc)).toLowerCase() === "cl" ? "/?" : "--version"];
        const tool = await invoke(version, output);
        report.native_toolchain = tool.launch_error || tool.timeout
            ? { command: version, error: tool.launch_error ?? "timed out" }
            : { command: version, exit: tool.exit, version: (tool.stdout + tool.stderr).split(/\r?\n/)[0] || null };
        for (const count of counts) {
            const units = count + 1;
            const root = join(output, `modules-${count}`), image = join(root, "app" + exeSuffix);
            const build = [compiler, "build", "package.toml", "--profile", "iteration", "--runtime-checks", "on", "--timings",
                "--cache-dir", join(root, "cache"), "-o", image];
            const rows: { restart: number; compiler_wall_seconds: number; exit: number | null; timing?: Timings; program_exit?: number | null }[] = [];
            const current = { command: build, sources: fixture(root, count), samples: rows,
                third_warm_seconds: undefined as number | undefined, median_warm_seconds: undefined as number | null | undefined };
            report.cases[units] = current;
            for (let index = 0; index <= (count === counts.at(-1) ? samples : 3); index++) {
                const result = await invoke(build, root);
                writeFileSync(join(root, `build-${index}.log`), result.stdout + result.stderr);
                const row: typeof rows[number] = { restart: index, compiler_wall_seconds: result.seconds, exit: result.exit };
                rows.push(row);
                requireExit(result, build);
                row.timing = timings(result.stderr);
                if (row.timing?.counts.c_units !== units) throw new Error(`expected ${units} generated C units`);
                if (index) checkWarm(row.timing.counts, units, apple);
                const program = await invoke([image], root);
                row.program_exit = program.exit;
                writeFileSync(join(root, `program-${index}.log`), program.stdout + program.stderr);
                requireExit(program, [image], 42);
            }
            current.third_warm_seconds = rows[3].timing!.total_seconds;
            current.median_warm_seconds = median(rows.slice(1).map(row => row.timing!.total_seconds));
            console.log(`${String(units).padStart(3)} units  third warm ${(current.third_warm_seconds * 1000).toFixed(2)} ms  median ${(current.median_warm_seconds! * 1000).toFixed(2)} ms`);
        }
    } catch (error) {
        report.error = error instanceof Error ? error.message : String(error);
        console.error(`Benchmark failed. See ${reportPath}`);
    } finally {
        save(reportPath, report);
    }
    return Number(report.error !== undefined);
});
