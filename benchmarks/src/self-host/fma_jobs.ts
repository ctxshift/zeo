import assert from "node:assert/strict";
import { copyFileSync, readFileSync, writeFileSync } from "node:fs";
import { availableParallelism } from "node:os";
import { basename, join, resolve } from "node:path";
import { capture, readTrace, traceEnvironment } from "../build/build_trace.ts";
import { cli, digest, integer, median, newDirectory, runCli, UsageError } from "../shared/harness.ts";
import { stageRuntimeRoot } from "../shared/runtime_inputs.ts";
import { repositoryRoot } from "../shared/paths.ts";
import { nativeJobUnits, phases } from "./fma_units.ts";

const windows = process.platform === "win32";
const suffix = windows ? ".exe" : "";
const archive = windows ? "probe.lib" : "probe.a";
const modes = [["serial", 1], ["default", undefined], ["constrained", 2]] as const;

function archiveSymbols(text: string) {
    const symbols = new Map<string, string>();
    if (windows) {
        const offsets = new Map([...text.matchAll(/^\s*(\d+) +([0-9A-F]+) *$/gmi)].map(match => [match[1], match[2]]));
        const members = new Map([...text.matchAll(/^Archive member name at ([0-9A-F]+): +(.+?)\/ *$/gmi)]
            .map(match => [match[1], basename(match[2])]));
        for (const [, index, symbol] of text.matchAll(/^\s*(\d+) +(zeo_fn_\w+) *$/gm)) {
            const member = members.get(offsets.get(index) ?? "");
            if (member) symbols.set(symbol, member);
        }
    } else {
        for (const [, member, symbol] of text.matchAll(/[:(]([^:()\/]+\.o)\)?:\s*[0-9a-f]+ +T +_?(zeo_fn_\w+)$/gmi)) {
            symbols.set(symbol, member);
        }
    }
    return symbols;
}

function checkSymbols(actual: Map<string, string>, expected: Map<string, string>) {
    for (const [symbol, member] of expected) {
        assert.equal(actual.get(symbol), member, `archive member for ${symbol}`);
    }
}

await runCli(import.meta.main, async () => {
    const config = cli("fma_jobs.ts --compiler PATH --input FMA_C --output DIR [--baseline-compiler PATH] [--samples N] [--timeout SECONDS] [--timing-only]", {
        compiler: { type: "string" }, input: { type: "string" }, output: { type: "string" }, "baseline-compiler": { type: "string" },
        samples: { type: "string", default: "3" }, timeout: { type: "string", default: "180" },
        "timing-only": { type: "boolean" },
    });
    if (!config) return 0;
    const samples = integer(config.required("samples"));
    const timeout = integer(config.required("timeout"));
    if (samples < 1 || samples > 20 || timeout < 1 || timeout > 2_147_483) throw new UsageError("invalid samples or timeout");
    const output = resolve(config.required("output"));
    const compiler = resolve(config.required("compiler"));
    const baseline = config.values["baseline-compiler"] && resolve(config.values["baseline-compiler"]);
    const fixture = join(output, "fixture");
    const input = resolve(config.required("input"));
    const timingOnly = config.flags.has("timing-only");
    const sources = nativeJobUnits(readFileSync(input, "utf8"), process.platform, process.arch);
    const nativeUnits = ["main", ...phases];
    const testSymbols = nativeUnits.map(name => {
        const suffix = name === "main" ? "bits" : name;
        const definition = sources.get(name)?.match(new RegExp(`\\b(zeo_fn_\\w+_wasm_fma_${suffix})\\([^\\r\\n]*\\) \\{`));
        assert.ok(definition, name);
        return definition[1];
    });
    newDirectory(output);
    const runtimeRoot = baseline ? stageRuntimeRoot(join(output, "runtime-inputs")) : repositoryRoot;
    newDirectory(fixture);
    const inputs = Object.fromEntries(nativeUnits.map(name => {
        const file = join(fixture, `${name}.c`);
        writeFileSync(file, sources.get(name)!);
        return [`${name}.c`, digest(file)];
    }));
    const manifest = join(fixture, "package.toml");
    writeFileSync(manifest, `manifest-version = 1
common-sources = ${JSON.stringify(Object.keys(inputs))}
[package]
name = "native-fma-jobs"
version = "0.1.0"
source-root = "."
[targets.probe]
kind = "static-library"
root-module = ""
`);
    writeFileSync(join(fixture, "answer.zeo"), "export C fn native_job_answer() -> i32 { return 42; }\n");
    const oracle = join(fixture, "oracle.c");
    writeFileSync(oracle, "extern int native_job_answer(void);\nint main(void) { return native_job_answer() == 42 ? 0 : 1; }\n");
    const variants = [...modes.map(([name, jobs]) => ({ name, jobs, tool: compiler })),
        ...(baseline ? [{ name: "baseline", jobs: undefined, tool: baseline }] : [])];

    async function run(args: string[], directory: string, jobs?: number) {
        newDirectory(directory);
        const env = traceEnvironment(!timingOnly, false, !timingOnly);
        delete env.ZEO_NATIVE_JOBS;
        if (jobs !== undefined) env.ZEO_NATIVE_JOBS = String(jobs);
        const result = await capture(args, directory, timeout, env, repositoryRoot);
        assert.equal(result.timedOut, false, result.stderr);
        assert.equal(result.exit, 0, result.stderr);
        return result;
    }

    async function readSymbols(library: string, directory: string) {
        const result = await run(windows
            ? ["dumpbin.exe", "/archivemembers", "/linkermember:2", library]
            : ["nm", "-A", "-g", library], directory);
        return archiveSymbols(readFileSync(result.stdout, "utf8"));
    }

    const rows = [];
    let members: string[] | undefined;
    for (let i = 0; i < samples; i++) {
        const shift = i % variants.length;
        for (const { name, jobs, tool } of [...variants.slice(shift), ...variants.slice(0, shift)]) {
            const directory = join(output, `${i + 1}-${name}`);
            newDirectory(directory);
            const library = join(directory, archive);
            const executable = join(directory, "program" + suffix);
            const result = await run([tool, "build", manifest, "--target", "probe", "--profile", "iteration",
                "--runtime-checks", "on", "--float-mode", "strict", "--linker", "system", "--no-cache",
                "--runtime-root", runtimeRoot, "-o", library], join(directory, "build"), jobs);
            const trace = await readTrace(result.stderr);
            if (timingOnly) assert.equal(trace, null, result.stderr);
            else {
                assert.ok(trace?.success, result.stderr);
                assert.equal(trace.object_misses, sources.size + 1, result.stderr);
            }
            if (trace && tool === compiler) {
                const limit = Math.min(jobs ?? Math.min(availableParallelism(), 4), trace.object_misses);
                assert.equal(trace.peak_native_compiles_in_flight, limit, result.stderr);
                assert.ok((trace.sampled_peak_native_compiles_running ?? 0) > 0, result.stderr);
                assert.ok((trace.sampled_peak_native_compiles_running ?? 0) <= limit, result.stderr);
            }
            const order = await run(windows ? ["lib.exe", "/nologo", "/list", library] : ["ar", "t", library], join(directory, "members"));
            const current = readFileSync(order.stdout, "utf8").split(/\r?\n/).filter(line => /\.(obj|o)$/.test(line)).map(line => basename(line));
            assert.equal(current.length, sources.size + 1);
            if (members) assert.deepEqual(current, members);
            const expected = new Map(testSymbols.map((symbol, index) => [symbol, current[index + 1]]));
            checkSymbols(await readSymbols(library, join(directory, "symbols")), expected);
            if (!members) {
                const wrong = join(directory, "missing-member" + (windows ? ".lib" : ".a"));
                if (windows) {
                    await run(["lib.exe", "/nologo", `/remove:${current[1]}`, `/out:${wrong}`, library],
                        join(directory, "remove-member"));
                } else {
                    copyFileSync(library, wrong);
                    await run(["ar", "d", wrong, current[1]], join(directory, "remove-member"));
                }
                const altered = await readSymbols(wrong, join(directory, "altered-symbols"));
                assert.throws(() => checkSymbols(altered, expected), /archive member for/);
            }
            members = current;
            await run(windows
                ? ["cl.exe", "/nologo", oracle, library, `/Fo${join(directory, "oracle.obj")}`, `/Fe${executable}`]
                : [process.env.CC ?? "cc", oracle, library, "-pthread", "-lm", "-o", executable], join(directory, "link-oracle"));
            await run([executable], join(directory, "run-oracle"));
            rows.push({ name, sample: i + 1, wallSeconds: result.wall_seconds, trace });
            writeFileSync(join(output, "samples.json"), JSON.stringify(rows, null, 2) + "\n");
            console.error(`${i + 1}-${name}: ${result.wall_seconds.toFixed(3)}s (${current.length} objects)`);
        }
    }
    const medians = Object.fromEntries(variants.map(({ name }) => [name, median(rows.filter(row => row.name === name).map(row => row.wallSeconds))]));
    writeFileSync(join(output, "summary.json"), JSON.stringify({
        platform: process.platform, architecture: process.arch, availableParallelism: availableParallelism(), timingOnly,
        compilerSha256: digest(compiler), baselineSha256: baseline && digest(baseline), inputSha256: digest(input), inputs, members, medians,
    }, null, 2) + "\n");
    return 0;
});
