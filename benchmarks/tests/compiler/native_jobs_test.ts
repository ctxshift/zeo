import assert from "node:assert/strict";
import { availableParallelism } from "node:os";
import { readFileSync, readdirSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { writeMatchPackage, writeMatchRevision } from "../../fixtures/generators/incremental_match.ts";
import { capture, readTrace, traceEnvironment } from "../../src/build/build_trace.ts";
import { cli, digest, integer, median, newDirectory, runCli, UsageError } from "../../src/shared/harness.ts";
import { repositoryRoot } from "../../src/shared/paths.ts";
import { stageRuntimeRoot } from "../../src/shared/runtime_inputs.ts";
import { verifyNativeJobProcesses } from "./native_jobs_lifecycle.ts";

const suffix = process.platform === "win32" ? ".exe" : "";
const modes = [["serial", "1"], ["default", undefined], ["constrained", "2"]] as const;

async function main() {
    const config = cli("tests/compiler/native_jobs_test.ts --compiler PATH --output DIR [--baseline-compiler PATH] [--samples N] [--timeout SECONDS] [--native-only] [--timing-only]", {
        compiler: { type: "string" }, "baseline-compiler": { type: "string" }, output: { type: "string" },
        samples: { type: "string", default: "1" }, timeout: { type: "string", default: "90" },
        "native-only": { type: "boolean" },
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
    newDirectory(output);
    const runtimeRoot = baseline ? stageRuntimeRoot(join(output, "runtime-inputs")) : repositoryRoot;
    newDirectory(fixture);
    const manifest = writeMatchPackage(fixture);
    const options = ["--target", "fixture", "--profile", "debug", "--runtime-checks", "on", "--float-mode", "strict",
        "--linker", "system", "--runtime-root", runtimeRoot];
    const nativeOnly = config.flags.has("native-only");
    const timingOnly = config.flags.has("timing-only");
    if (nativeOnly) {
        const input = join(fixture, "concurrency.txt");
        writeFileSync(input, "1\n");
        options.push("--comptime-input", `concurrency=${input}`);
    }

    function nativeCache(directory: string) {
        const cache = join(directory, "cache");
        if (nativeOnly) {
            newDirectory(cache);
            for (const bucket of ["objects", "native-objects", "links", "observed", "native-probes", "object-closures", "deps", "debug-objects"]) {
                newDirectory(join(cache, bucket));
            }
        }
        return cache;
    }

    async function run(directory: string, argv: string[], code: number, jobs?: string) {
        newDirectory(directory);
        const env = traceEnvironment(!timingOnly, false, !timingOnly);
        delete env.ZEO_NATIVE_JOBS;
        if (jobs !== undefined) env.ZEO_NATIVE_JOBS = jobs;
        if (process.platform === "win32") env.VSLANG = "1033";
        const result = await capture(argv, directory, timeout, env, repositoryRoot);
        assert.equal(result.interrupted, false, result.stderr);
        assert.equal(result.timedOut, false, result.stderr);
        assert.equal(result.launchError, undefined, result.stderr);
        assert.equal(result.exit, code, result.stderr);
        return { ...result, trace: await readTrace(result.stderr) };
    }

    async function collect(name: string, directory: string, image: string, cache: string, tool: string, jobs: string | undefined,
        misses: number, hits: number, oracle: number) {
        const log = join(directory, name);
        const result = await run(log, [tool, "build", manifest, ...options, "--cache-dir", cache, "-o", image], 0, jobs);
        const trace = result.trace;
        if (timingOnly) {
            assert.equal(trace, null, result.stderr);
        } else {
            assert.ok(trace?.success, result.stderr);
            assert.deepEqual([trace.object_misses, trace.object_hits], [misses, hits]);
            assert.equal(trace.link_hits, misses === 0 ? 1 : 0);
            if (tool === compiler) {
                const peak = trace.peak_native_compiles_in_flight;
                const limit = jobs ? Number(jobs) : Math.min(availableParallelism(), 4);
                assert.equal(peak, Math.min(limit, misses), result.stderr);
            }
            if (misses) assert.equal(trace.phases.compile_c.child_samples, misses, result.stderr);
            assert.ok(trace.peak_compiler_resident_bytes && trace.sampled_peak_scratch_bytes, result.stderr);
        }
        await run(join(log, "run"), [image], oracle);
        assert.ok(!readdirSync(directory).some(path => path.startsWith(".zeo-build-")));
        console.error(`Native jobs ${directory}/${name} ${result.wall_seconds.toFixed(3)}s`);
        return { name, wallSeconds: result.wall_seconds, trace };
    }

    const rows = [];
    const variants = [...modes.map(([name, jobs]) => ({ name, jobs, tool: compiler })),
        ...(baseline ? [{ name: "baseline", jobs: undefined, tool: baseline }] : [])];
    for (let sample = 0; sample < samples; sample++) {
        const order = [...variants.slice(sample % variants.length), ...variants.slice(0, sample % variants.length)];
        for (const { name, jobs, tool } of order) {
            const directory = join(output, `${sample + 1}-${name}`);
            newDirectory(directory);
            const image = join(directory, "program" + suffix);
            const cache = nativeCache(directory);
            writeMatchRevision(fixture, "original");
            const cold = await collect("cold", directory, image, cache, tool, jobs, 9, 0, 42);
            const warm = await collect("warm", directory, image, cache, tool, jobs, 0, 9, 42);
            writeMatchRevision(fixture, "private");
            const edit = await collect("private", directory, image, cache, tool, jobs, 1, 8, 43);
            rows.push({ name, sample: sample + 1, cold, warm, edit });
            writeFileSync(join(output, "samples.json"), JSON.stringify(rows, null, 2) + "\n");
        }
    }

    const clean = join(output, "clean-edit");
    newDirectory(clean);
    const image = join(clean, "program" + suffix);
    const cache = nativeCache(clean);
    await collect("oracle", clean, image, cache, compiler, "1", 9, 0, 43);
    if (timingOnly) {
        writeSummary();
        return 0;
    }
    const failure = [compiler, "build", manifest, ...options, "--cache-dir", cache, "-o", image];
    for (const setting of ["0", "33", "2x", "18446744073709551616"]) {
        const invalid = await run(join(output, `invalid-${setting}`), failure, 1, setting);
        assert.match(readFileSync(invalid.stderr, "utf8"), /ZEO_NATIVE_JOBS must be a decimal integer/);
        assert.equal(invalid.trace?.object_misses, 0);
    }

    const oldManifest = readFileSync(manifest, "utf8");
    const first = join(fixture, "first.c");
    const second = join(fixture, "second.c");
    const firstGood = "int first(void) { return 1; }\n";
    const secondGood = "int second(void) { return 2; }\n";
    writeFileSync(first, firstGood);
    writeFileSync(second, secondGood);
    writeFileSync(manifest, oldManifest.replace("manifest-version = 1", 'manifest-version = 1\ncommon-sources = ["first.c", "second.c"]'));
    const primed = await run(join(output, "prime-failure"), failure, 0, "2");
    assert.ok(primed.trace?.success);
    const originalImage = digest(image);
    writeFileSync(first, "int first(void) { return FIRST_NATIVE_JOB_ERROR; }\n");
    writeFileSync(second, "int second(void) { return SECOND_NATIVE_JOB_ERROR; }\n");
    for (const jobs of ["1", "2"]) {
        const failed = await run(join(output, `failed-${jobs}`), failure, 1, jobs);
        assert.equal(failed.trace?.success, false);
        assert.equal(failed.trace?.peak_native_compiles_in_flight, Number(jobs));
        assert.equal(failed.trace?.link_misses, 0);
        const stderr = readFileSync(failed.stderr, "utf8");
        assert.match(stderr, /FIRST_NATIVE_JOB_ERROR/);
        assert.doesNotMatch(stderr, /SECOND_NATIVE_JOB_ERROR/);
        assert.equal(digest(image), originalImage);
        assert.ok(!readdirSync(clean).some(path => path.startsWith(".zeo-build-")));
    }
    if (process.platform === "win32") {
        writeFileSync(second, '#include "SECOND_NATIVE_JOB_MISSING.h"\n');
        for (const jobs of ["1", "2", "32"]) {
            const failed = await run(join(output, `mixed-failure-${jobs}`), failure, 1, jobs);
            const stderr = readFileSync(failed.stderr, "utf8");
            assert.match(stderr, /FIRST_NATIVE_JOB_ERROR/);
            assert.doesNotMatch(stderr, /SECOND_NATIVE_JOB_MISSING/);
            assert.equal(digest(image), originalImage);
            assert.ok(!readdirSync(clean).some(path => path.startsWith(".zeo-build-")));
        }
    }
    writeFileSync(first, firstGood);
    writeFileSync(second, secondGood);
    await collect("recovery", clean, image, cache, compiler, "2", 0, 11, 43);
    await collect("switch-limit", clean, image, cache, compiler, "1", 0, 11, 43);

    const small = join(output, "small.zeo");
    const smallImage = join(output, "small" + suffix);
    writeFileSync(small, "fn main() -> i32 { return 17; }\n");
    const smallBuild = await run(join(output, "small-build"), [compiler, "build", small, "--no-cache",
        "--runtime-root", runtimeRoot, "--runtime-checks", "on", "-o", smallImage], 0);
    assert.equal(smallBuild.trace?.peak_native_compiles_in_flight, 1);
    await run(join(output, "small-run"), [smallImage], 17);

    await verifyNativeJobProcesses(compiler, join(output, "processes"), timeout);

    writeSummary();
    return 0;

    function writeSummary() {
        const medians = Object.fromEntries(variants.map(({ name }) => {
            const group = rows.filter(row => row.name === name);
            return [name, {
                cold: median(group.map(row => row.cold.wallSeconds)),
                warm: median(group.map(row => row.warm.wallSeconds)),
                privateEdit: median(group.map(row => row.edit.wallSeconds)),
            }];
        }));
        writeFileSync(join(output, "summary.json"), JSON.stringify({
            platform: process.platform, architecture: process.arch, availableParallelism: availableParallelism(), nativeOnly, timingOnly,
            compilerSha256: digest(compiler), baselineSha256: baseline && digest(baseline), medians,
        }, null, 2) + "\n");
    }
}

await runCli(import.meta.main, main);
