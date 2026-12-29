import assert from "node:assert/strict";
import { existsSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import { basename, join } from "node:path";
import { writeMatchPackage, writeMatchRevision, withoutLastMatchArm } from "../../fixtures/generators/incremental_match.ts";
import { capture, readTrace, traceEnvironment } from "../../src/build/build_trace.ts";
import { digest, files, newDirectory, relativePath, UsageError } from "../../src/shared/harness.ts";
import { repositoryRoot } from "../../src/shared/paths.ts";

function coldIndex(cache: string) {
    const names = readdirSync(join(cache, "codegen")).filter(name => name.endsWith(".index"));
    assert.equal(names.length, 1);
    return names[0];
}

function unitDigests(cache: string, index: string) {
    const units: Record<string, string> = {};
    for (const line of readFileSync(join(cache, "codegen", index), "utf8").split(/\r?\n/)) {
        const [tag, , name, hash] = line.split("\t");
        if (tag !== "unit") continue;
        assert.match(hash, /^[a-f0-9]{64}$/);
        assert.equal(digest(join(cache, "generated", hash + ".c")), hash);
        const unit = basename(name);
        assert.ok(!Object.hasOwn(units, unit), unit);
        units[unit] = hash;
    }
    assert.equal(Object.keys(units).length, 9);
    return units;
}

function batchHeader(include: string, offset: number) {
    return include + `static inline int32_t batch_fixture_offset(void) { return ${offset}; }\n`;
}

function assertMsvcPreprocess(trace: Awaited<ReturnType<typeof readTrace>>, count: number, label: string) {
    assert.ok(trace, label);
    assert.equal(trace.phases.preprocess.calls, count, label);
    assert.equal(trace.phases.preprocess.child_samples, count, label);
    assert.equal(trace.msvc_generated_preprocesses, count, label);
    assert.equal(trace.msvc_generated_proof_hits ?? 0, 0, label);
}

async function collect(compiler: string, source: string, manifest: string, work: string, output: string, timeout: number, msvcParent?: string) {
    newDirectory(work);
    newDirectory(output);
    const env = traceEnvironment(true, false, false);
    delete env.ZEO_CACHE_MAX_BYTES;
    delete env.ZEO_CACHE_MAX_ENTRIES;
    if (process.platform === "win32") env.VSLANG = "1033";
    const header = msvcParent && join(work, "include", "stdint.h");
    let headerSource = "";
    if (header) {
        const sdkHeader = env.INCLUDE?.split(";").filter(Boolean).map(directory => join(directory, "stdint.h")).find(existsSync);
        assert.ok(sdkHeader, "The MSVC INCLUDE path must contain stdint.h");
        const include = join(work, "include");
        newDirectory(include);
        headerSource = `#pragma once\n#include "${sdkHeader.replaceAll("\\", "/")}"\n`;
        writeFileSync(header, batchHeader(headerSource, 0));
        env.INCLUDE = `${include};${env.INCLUDE}`;
    }
    const samples: Record<string, unknown> = {};
    const compilerSha256 = digest(compiler);
    const run = async (name: string, args: string[], expected = 0) => {
        const logs = join(output, name);
        newDirectory(logs);
        const result = await capture(args, logs, timeout, env, repositoryRoot);
        const stderr = readFileSync(result.stderr, "utf8");
        assert.equal(result.timedOut, false, result.stderr);
        assert.equal(result.launchError, undefined, result.stderr);
        assert.equal(result.exit, expected, stderr);
        const timing = stderr.split(/\r?\n/).find(line => line.startsWith('{"kind":"zeo.timings.v1",'));
        const trace = await readTrace(result.stderr);
        samples[name] = { exit: result.exit, wallSeconds: result.wall_seconds, counts: timing && JSON.parse(timing).counts, trace };
        writeFileSync(join(output, "samples.json"), JSON.stringify({ compilerSha256, samples }, null, 2) + "\n");
        console.error(`Scaled incremental build ${name} ${result.wall_seconds.toFixed(3)}s`);
        return { stderr, trace };
    };

    const suffix = process.platform === "win32" ? ".exe" : "";
    const cache = join(work, "cache");
    const binary = join(msvcParent ?? work, "program" + suffix);
    const cOutput = join(work, "c");
    const target = [manifest, "--target", "fixture"];
    const options = ["--profile", "debug", "--runtime-checks", "on", "--float-mode", "strict", "--timings", "--explain"];
    const build = [compiler, "build", ...target, ...options, "--linker", "system", "--runtime-root", repositoryRoot];

    writeMatchRevision(source, "original", Boolean(header));
    for (let i = 1; i <= 3; i++) await run(`check-${i}`, [compiler, "check", ...target]);
    const emitted = await run("emit-c", [compiler, "emit-c", manifest, "-o", cOutput, "--target", "fixture",
        ...options, "--cache-dir", join(work, "emit-cache")]);
    assert.equal(emitted.trace?.object_misses, 0);
    assert.equal(emitted.trace?.link_misses, 0);
    const cDigests = Object.fromEntries(files(cOutput).filter(path => /\.[ch]$/.test(path)).sort().map(path => [relativePath(cOutput, path), digest(path)]));
    assert.ok(Object.keys(cDigests).length >= 9);

    const units: Record<string, Record<string, string>> = {};
    let originalIndex = "";
    let privateCaller: string | undefined;
    let warmValidationCpuNs = 0;
    for (const [revision, exit, compiled] of [
        ["original", 42, 9], ["unchanged", 42, 0], ["private", 43, 1], ["observed", 44, 2], ["revert", 42, 0],
    ] as const) {
        if (revision !== "unchanged") writeMatchRevision(source, revision === "revert" ? "original" : revision, Boolean(header));
        if (revision === "private") privateCaller = digest(join(source, "main.zeo"));
        if (revision === "observed") assert.equal(digest(join(source, "main.zeo")), privateCaller);
        const { trace } = await run(revision, [...build, "--cache-dir", cache, "-o", binary]);
        if (revision === "unchanged") warmValidationCpuNs = trace?.phases.cache_validate.compiler_cpu_ns ?? 0;
        if (msvcParent) {
            // The absolute SDK include declines guarded capture, so both batch passes must replay.
            assertMsvcPreprocess(trace, 3, revision);
            assert.equal(trace?.object_hits, 9 - compiled, revision);
            assert.equal(trace?.link_hits, compiled ? 0 : 1, revision);
        }
        assert.equal(trace?.object_misses, compiled, revision);
        assert.equal(trace?.link_misses, compiled ? 1 : 0, revision);
        assert.equal(trace?.frontend_cache_hits, compiled ? 0 : 1, revision);
        await run(`execute-${revision}`, [binary], exit);
        if (revision === "original") originalIndex = coldIndex(cache);
        let index = originalIndex;
        if (revision === "private" || revision === "observed") {
            const freshCache = join(work, `${revision}-fresh-cache`);
            const freshBinary = join(msvcParent ?? work, `${revision}-fresh` + suffix);
            await run(`${revision}-oracle`, [...build, "--cache-dir", freshCache, "-o", freshBinary]);
            await run(`execute-${revision}-oracle`, [freshBinary], exit);
            index = coldIndex(freshCache);
            assert.deepEqual(unitDigests(cache, index), unitDigests(freshCache, index));
        }
        units[revision] = unitDigests(cache, index);
    }

    if (msvcParent && header) {
        const replayBinary = join(msvcParent, "replay" + suffix);
        const replay = await run("per-unit-control", [...build, "--no-cache", "-o", replayBinary]);
        assertMsvcPreprocess(replay.trace, 18, "per-unit control");
        assert.equal(replay.trace?.object_misses, 9);
        await run("execute-per-unit-control", [replayBinary], 42);

        writeFileSync(header, batchHeader(headerSource, 3));
        await run("execute-stale-native-header-control", [replayBinary], 42);
        const changed = await run("native-header-edited", [...build, "--cache-dir", cache, "-o", binary]);
        assert.equal(changed.trace?.frontend_cache_hits, 1);
        assertMsvcPreprocess(changed.trace, 3, "native header edit");
        assert.equal(changed.trace?.object_misses, 9);
        assert.equal(changed.trace?.link_misses, 1);
        assert.deepEqual(unitDigests(cache, originalIndex), units.original);
        await run("execute-native-header-edited", [binary], 45);

        const freshCache = join(work, "header-fresh-cache");
        const freshBinary = join(msvcParent, "header-fresh" + suffix);
        const fresh = await run("native-header-edited-oracle", [...build, "--cache-dir", freshCache, "-o", freshBinary]);
        assert.equal(fresh.trace?.frontend_cache_misses, 1);
        assertMsvcPreprocess(fresh.trace, 3, "clean native header edit oracle");
        assert.equal(fresh.trace?.object_misses, 9);
        assert.equal(fresh.trace?.link_misses, 1);
        assert.deepEqual(unitDigests(freshCache, coldIndex(freshCache)), units.original);
        await run("execute-native-header-edited-oracle", [freshBinary], 45);

        const message = "zeo batch fallback marker";
        writeFileSync(header, `#error ${message}\n`);
        const previous = digest(binary);
        const failed = await run("preprocess-failure", [...build, "--cache-dir", cache, "-o", binary], 1);
        // Guarded capture and the ordinary batch fail before the individual invocation reports the error.
        assertMsvcPreprocess(failed.trace, 3, "preprocess failure");
        assert.equal(failed.trace?.phases.compile_c.child_samples, 0);
        assert.equal(failed.stderr.split(message).length - 1, 1, failed.stderr);
        assert.match(failed.stderr, /stdint\.h\(1\).*error C1189/);
        assert.equal(digest(binary), previous);
    }

    const file = join(source, "block_0.zeo");
    const original = readFileSync(file, "utf8");
    const invalid = withoutLastMatchArm(original);
    assert.notEqual(invalid, original);
    writeFileSync(file, invalid);
    try {
        const { stderr, trace } = await run("invalid", [compiler, "check", ...target, "--diagnostic-format=json"], 1);
        assert.equal(trace?.success, false);
        const diagnostic = stderr.split(/\r?\n/).find(line => line.startsWith('{"diagnostics":'));
        assert.ok(diagnostic, stderr);
        assert.match(diagnostic, /non-exhaustive/);
        const oracle = { cDigests, units, diagnostic: JSON.parse(diagnostic) };
        writeFileSync(join(output, "oracle.json"), JSON.stringify(oracle, null, 2) + "\n");
        return { oracle, warmValidationCpuNs };
    } finally {
        writeFileSync(file, original);
    }
}

export async function runScaledIncremental(compiler: string, baseline: string | undefined, work: string, output: string, timeout: number) {
    const source = join(work, "source");
    newDirectory(source);
    const manifest = writeMatchPackage(source);
    // Match the paths' lengths so a toolchain limit cannot skew the paired comparison.
    const expected = baseline && await collect(baseline, source, manifest, join(work, "a"), join(output, "baseline"), timeout);
    const actual = await collect(compiler, source, manifest, join(work, "b"), join(output, "candidate"), timeout);
    if (expected) assert.deepEqual(actual.oracle, expected.oracle);
}

export async function runMsvcBatchPaths(compiler: string, work: string, output: string, timeout: number) {
    assert.equal(process.platform, "win32", "MSVC batch paths require Windows");
    assert.equal(process.arch, "x64", "This fixture qualifies the x64 MSVC toolchain");
    assert.ok(!process.env.CC && process.env.INCLUDE, "Use the default MSVC toolchain");
    if (!/^[\x20-\x7e]+$/.test(work) || work.length > 96) {
        throw new UsageError("--msvc-batch-paths requires an ASCII --work path of at most 96 characters after resolving it to an absolute path");
    }
    newDirectory(output);
    newDirectory(work);
    const source = join(work, "source");
    newDirectory(source);
    const manifest = writeMatchPackage(source);
    let control: Awaited<ReturnType<typeof collect>> | undefined;
    let shortPathCpuNs = 0;
    // The former nested paths were 259 and 260 characters. At 145 the former
    // outer stage also made a 70-character generated C basename exceed MAX_PATH.
    for (const length of [100, 101, 106, 107, 145]) {
        const parent = join(work, "p " + "p".repeat(length - work.length - 3));
        assert.equal(parent.length, length);
        assert.equal(Buffer.byteLength(parent), length);
        const sample = await collect(compiler, source, manifest, join(work, String(length)), join(output, String(length)), timeout, parent);
        if (control) assert.deepEqual(sample.oracle, control.oracle);
        control = sample;
        assert.ok(sample.warmValidationCpuNs > 0, `Missing validation CPU time at parent length ${length}`);
        if (length === 106) shortPathCpuNs = sample.warmValidationCpuNs;
        if (length >= 107) {
            // Allow ample host variance while detecting a fallback to portable hashing.
            assert.ok(sample.warmValidationCpuNs <= 4 * shortPathCpuNs + 250_000_000,
                `Warm validation CPU at parent length ${length}: ${sample.warmValidationCpuNs} ns, short control: ${shortPathCpuNs} ns`);
        }
    }
}
