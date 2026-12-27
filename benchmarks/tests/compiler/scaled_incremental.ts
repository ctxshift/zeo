import assert from "node:assert/strict";
import { readFileSync, readdirSync, writeFileSync } from "node:fs";
import { basename, join } from "node:path";
import { writeMatchPackage, writeMatchRevision, withoutLastMatchArm } from "../../fixtures/generators/incremental_match.ts";
import { capture, readTrace, traceEnvironment } from "../../src/build/build_trace.ts";
import { digest, files, newDirectory, relativePath } from "../../src/shared/harness.ts";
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

async function collect(compiler: string, source: string, manifest: string, work: string, output: string, timeout: number) {
    newDirectory(work);
    newDirectory(output);
    const env = traceEnvironment(true, false, false);
    delete env.ZEO_CACHE_MAX_BYTES;
    delete env.ZEO_CACHE_MAX_ENTRIES;
    if (process.platform === "win32") env.VSLANG = "1033";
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
        samples[name] = { wallSeconds: result.wall_seconds, counts: timing && JSON.parse(timing).counts, trace };
        writeFileSync(join(output, "samples.json"), JSON.stringify({ compilerSha256, samples }, null, 2) + "\n");
        console.error(`Scaled incremental build ${name} ${result.wall_seconds.toFixed(3)}s`);
        return { stderr, trace };
    };

    const suffix = process.platform === "win32" ? ".exe" : "";
    const cache = join(work, "cache");
    const binary = join(work, "program" + suffix);
    const cOutput = join(work, "c");
    const target = [manifest, "--target", "fixture"];
    const options = ["--profile", "debug", "--runtime-checks", "on", "--float-mode", "strict", "--timings", "--explain"];
    const build = [compiler, "build", ...target, ...options, "--linker", "system", "--runtime-root", repositoryRoot];

    writeMatchRevision(source, "original");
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
    for (const [revision, exit, compiled] of [
        ["original", 42, 9], ["unchanged", 42, 0], ["private", 43, 1], ["observed", 44, 2], ["revert", 42, 0],
    ] as const) {
        if (revision !== "unchanged") writeMatchRevision(source, revision === "revert" ? "original" : revision);
        if (revision === "private") privateCaller = digest(join(source, "main.zeo"));
        if (revision === "observed") assert.equal(digest(join(source, "main.zeo")), privateCaller);
        const { trace } = await run(revision, [...build, "--cache-dir", cache, "-o", binary]);
        assert.equal(trace?.object_misses, compiled, revision);
        assert.equal(trace?.link_misses, compiled ? 1 : 0, revision);
        assert.equal(trace?.frontend_cache_hits, compiled ? 0 : 1, revision);
        await run(`execute-${revision}`, [binary], exit);
        if (revision === "original") originalIndex = coldIndex(cache);
        let index = originalIndex;
        if (revision === "private" || revision === "observed") {
            const freshCache = join(work, `${revision}-fresh-cache`);
            const freshBinary = join(work, `${revision}-fresh` + suffix);
            await run(`${revision}-oracle`, [...build, "--cache-dir", freshCache, "-o", freshBinary]);
            await run(`execute-${revision}-oracle`, [freshBinary], exit);
            index = coldIndex(freshCache);
            assert.deepEqual(unitDigests(cache, index), unitDigests(freshCache, index));
        }
        units[revision] = unitDigests(cache, index);
    }

    const file = join(source, "block_0.zeo");
    const original = readFileSync(file, "utf8");
    const invalid = withoutLastMatchArm(original);
    assert.notEqual(invalid, original);
    writeFileSync(file, invalid);
    try {
        const { stderr } = await run("invalid", [compiler, "check", ...target, "--diagnostic-format=json"], 1);
        assert.match(stderr, /non-exhaustive/);
        const oracle = { cDigests, units, diagnostic: JSON.parse(stderr) };
        writeFileSync(join(output, "oracle.json"), JSON.stringify(oracle, null, 2) + "\n");
        return oracle;
    } finally {
        writeFileSync(file, original);
    }
}

export async function runScaledIncremental(compiler: string, baseline: string | undefined, work: string, output: string, timeout: number) {
    const source = join(work, "source");
    newDirectory(source);
    const manifest = writeMatchPackage(source);
    // Unequal staging path lengths can force only one side out of MSVC batch preprocessing.
    const expected = baseline && await collect(baseline, source, manifest, join(work, "a"), join(output, "baseline"), timeout);
    const actual = await collect(compiler, source, manifest, join(work, "b"), join(output, "candidate"), timeout);
    if (expected) assert.deepEqual(actual, expected);
}
