import assert from "node:assert/strict";
import { appendFileSync, closeSync, copyFileSync, fstatSync, openSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { writeMatchPackage, writeMatchRevision } from "../../fixtures/generators/incremental_match.ts";
import { capture, readTrace, traceEnvironment } from "../../src/build/build_trace.ts";
import { digest, newDirectory, UsageError } from "../../src/shared/harness.ts";
import { repositoryRoot } from "../../src/shared/paths.ts";

export async function runBuildImageIdentity(compiler: string, work: string, output: string, timeout: number) {
    if (process.platform !== "linux") throw new UsageError("--linux-image-identity requires Linux");
    const fixture = join(work, "fixture");
    newDirectory(fixture);
    const manifest = writeMatchPackage(fixture);
    const args = ["build", manifest, "--target", "fixture", "--profile", "debug", "--runtime-checks", "on", "--float-mode", "strict",
        "--linker", "system", "--runtime-root", repositoryRoot];
    const env = traceEnvironment(true, false, true);
    const cache = join(work, "cache");
    const image = join(work, "program");
    const copy = join(work, "copied-compiler");
    const racingCopy = join(work, "running-compiler");
    const replacement = join(work, "replacement-compiler");
    copyFileSync(compiler, copy);
    copyFileSync(compiler, racingCopy);
    copyFileSync(compiler, replacement);
    appendFileSync(replacement, Buffer.from([1]));
    const originalSha = digest(compiler);
    const replacementSha = digest(replacement);
    assert.equal(digest(copy), originalSha);
    assert.notEqual(replacementSha, originalSha);

    const preload = join(work, "image-identity-replace.so");
    const probe = join(repositoryRoot, "benchmarks/fixtures/native-cache/image_identity_replace.c");
    const probeBuild = join(output, "replacement-hook");
    newDirectory(probeBuild);
    const hook = await capture([process.env.CC || "cc", "-std=c11", "-shared", "-fPIC", probe, "-ldl", "-o", preload],
        probeBuild, timeout, env, repositoryRoot);
    assert.equal(hook.exit, 0, hook.stderr);
    const samples = [];

    async function build(name: string, tool: string, sha: string, frontendHit: number, objectsCompiled: number, expectedExit: number,
        buildCache = cache, program = image, buildEnv = env) {
        const directory = join(output, name);
        newDirectory(directory);
        const result = await capture([tool, ...args, "--cache-dir", buildCache, "-o", program], directory, timeout, buildEnv, repositoryRoot);
        assert.equal(result.timedOut, false, result.stderr);
        assert.equal(result.exit, 0, result.stderr);
        const trace = await readTrace(result.stderr);
        assert.ok(trace?.success, result.stderr);
        assert.equal(trace.phases.check_compiler_identity.calls, 1);
        assert.equal(trace.frontend_cache_hits, frontendHit);
        assert.equal(trace.frontend_cache_misses, 1 - frontendHit);
        assert.equal(trace.object_misses, objectsCompiled);
        assert.equal(trace.object_hits, 9 - objectsCompiled);
        assert.equal(trace.link_hits, objectsCompiled === 0 ? 1 : 0);
        assert.equal(trace.link_misses, objectsCompiled === 0 ? 0 : 1);
        const manifests = join(buildCache, "source-manifests");
        const observations = readdirSync(manifests).filter(name => name.endsWith(".last"));
        assert.equal(observations.length, 1);
        const compilerLine = readFileSync(join(manifests, observations[0]), "utf8").split("\n").find(line => line.startsWith("compiler\t"));
        assert.equal(compilerLine, `compiler\t${sha}`);
        const run = join(directory, "run");
        newDirectory(run);
        const oracle = await capture([program], run, timeout, env, repositoryRoot);
        assert.equal(oracle.timedOut, false, oracle.stderr);
        assert.equal(oracle.exit, expectedExit, oracle.stderr);
        samples.push({ name, sha, wallSeconds: result.wall_seconds, trace });
        writeFileSync(join(output, "samples.json"), JSON.stringify(samples, null, 2) + "\n");
        console.error(`Linux image identity ${name} ${result.wall_seconds.toFixed(3)}s`);
    }

    await build("cold", compiler, originalSha, 0, 9, 42);
    await build("warm", compiler, originalSha, 1, 0, 42);
    await build("same-image-new-path", copy, originalSha, 1, 0, 42);
    appendFileSync(copy, Buffer.from([0]));
    const changedSha = digest(copy);
    assert.notEqual(changedSha, originalSha);
    await build("changed-image-same-path", copy, changedSha, 0, 0, 42);
    const runningFile = openSync(racingCopy, "r");
    try {
        const before = fstatSync(runningFile, { bigint: true });
        await build("replaced-during-image-read", racingCopy, originalSha, 1, 0, 42, cache, image, {
            ...env, LD_PRELOAD: preload, ZEO_TEST_RUNNING_IMAGE: racingCopy, ZEO_TEST_REPLACEMENT_IMAGE: replacement,
        });
        const after = fstatSync(runningFile, { bigint: true });
        assert.equal(after.nlink, 0n);
        assert.notEqual(after.ctimeNs, before.ctimeNs);
    } finally {
        closeSync(runningFile);
    }
    assert.equal(digest(racingCopy), replacementSha, "the read hook must replace the executable path");
    await build("fresh-process-replacement-image", racingCopy, replacementSha, 0, 0, 42);
    await build("reused-original-image", compiler, originalSha, 1, 0, 42);

    writeMatchRevision(fixture, "private");
    await build("private-edit", compiler, originalSha, 0, 1, 43);
    await build("clean-edit-oracle", compiler, originalSha, 0, 9, 43, join(work, "clean-cache"), join(work, "clean-program"));
}
