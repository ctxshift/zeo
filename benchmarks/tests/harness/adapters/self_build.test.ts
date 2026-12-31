import assert from "node:assert/strict";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { spawn } from "node:child_process";
import { once } from "node:events";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { test } from "node:test";
import type { TestContext } from "node:test";
import { command, digest } from "../../../src/shared/harness.ts";
import { pairedRuntimeInputs, stagedRuntimeInputs } from "../../../src/shared/input_identity.ts";
import { appleCompiler, archiveConfig, buildArgs, buildEnvironment, cacheEvidence, checkArgs, configureBenchmarkCompiler,
    directNativeTool, nativeEnvironmentFingerprint, runSamples, scenarios, stageSeedRuntime, verifyFinalInputs }
    from "../../../src/self-host/self_build.ts";
import type { Sample } from "../../../src/self-host/self_build.ts";
import { exeSuffix, repo } from "../../../src/shared/specialty.ts";
import { stageLockedPackages } from "../../../src/self-host/self_build_packages.ts";
import { stageRuntimeRoot } from "../../../src/shared/runtime_inputs.ts";

const identity = "compiler/src/build_identity/build_identity.zeo";
const guide = "compiler/src/driver/guide.zeo";
const sourceText = readFileSync(join(repo, identity), "utf8");
const guideText = readFileSync(join(repo, guide), "utf8");

test("self-build keeps default MSVC discovery and pins explicit compiler choices", () => {
    const discovered: NodeJS.ProcessEnv = { INCLUDE: "headers" };
    assert.equal(configureBenchmarkCompiler(discovered, "toolchain/cl.exe", true), true);
    assert.deepEqual(discovered, { INCLUDE: "headers" });
    const overridden: NodeJS.ProcessEnv = { cc: "clang-cl" };
    assert.equal(configureBenchmarkCompiler(overridden, "toolchain/clang-cl.exe", true), false);
    assert.deepEqual(overridden, { CC: "toolchain/clang-cl.exe" });
    const posix: NodeJS.ProcessEnv = {};
    assert.equal(configureBenchmarkCompiler(posix, "toolchain/clang", false), false);
    assert.deepEqual(posix, { CC: "toolchain/clang" });
});

type Fault = "missing" | "seed-copy" | "stale-private" | "wrong-public-identity" | "stale-revert"
    | "wrong-executable" | "failed" | "timeout" | "bad-probe" | "stale-guide" | "stale-guide-revert"
    | "missing-trace" | "unexpected-check-cache" | "negative-check-count" | "stateful-count" | "missing-check-work"
    | "warm-relink" | "missing-test-view" | "missing-link-phase" | "hidden-warm-link" | "wrong-link-explanation"
    | "wrong-compile-counter" | "wrong-compile-duration" | "broad-private-edit" | "changed-private-unit-count";

function scratch(t: TestContext) {
    const directory = mkdtempSync(join(tmpdir(), "zeo-self-build-"));
    t.after(() => rmSync(directory, { recursive: true, force: true }));
    return directory;
}

test("self-build stages the archived runtime layout required by its seed", t => {
    const current = "runtime";
    const legacy = "src/codegen/runtime";
    for (const [source, seed] of [[current, current], [legacy, legacy], [current, legacy], [legacy, current]]) {
        const directory = scratch(t);
        mkdirSync(join(directory, source), { recursive: true });
        const helper = join(directory, source, "integer.c");
        writeFileSync(helper, "archived runtime bytes");
        const hashes = stageSeedRuntime(directory, source, seed);
        assert.deepEqual(hashes, { [`${source}/integer.c`]: digest(helper), [`${seed}/integer.c`]: digest(helper) });
    }
});

test("paired runs share a staged runtime with either checkout layout", t => {
    for (const layout of ["runtime", "src/codegen/runtime"]) {
        const path = scratch(t);
        const checkout = join(path, "checkout");
        const runtime = join(checkout, layout);
        const native = join(checkout, "compiler/src/native");
        const assets = join(checkout, "assets");
        for (const directory of [runtime, native, assets]) mkdirSync(directory, { recursive: true });
        writeFileSync(join(runtime, "integer.c"), "runtime bytes\n");
        writeFileSync(join(native, "bootstrap_runtime.h"), 'include "integer.c"\n');
        writeFileSync(join(assets, "wasi-wit-0.3.1.tar.gz"), "wasm asset\n");
        const staged = stageRuntimeRoot(join(path, "staged"), checkout);
        assert.equal(digest(join(staged, "runtime/integer.c")), digest(join(runtime, "integer.c")));
        assert.equal(digest(join(staged, "src/codegen/runtime/integer.c")), digest(join(runtime, "integer.c")));
        assert.equal(digest(join(staged, "compiler/src/native/bootstrap_runtime.h")), digest(join(native, "bootstrap_runtime.h")));
        assert.equal(digest(join(staged, "assets/wasi-wit-0.3.1.tar.gz")), digest(join(assets, "wasi-wit-0.3.1.tar.gz")));
        const expected = pairedRuntimeInputs(checkout);
        assert.deepEqual(stagedRuntimeInputs(staged), expected);
        for (const name of Object.keys(expected)) {
            const file = join(staged, name);
            const original = readFileSync(file);
            writeFileSync(file, "changed");
            assert.notDeepEqual(stagedRuntimeInputs(staged), expected);
            writeFileSync(file, original);
        }
        const alternate = layout === "runtime" ? "src/codegen/runtime" : "runtime";
        assert.ok(!existsSync(join(checkout, alternate)));
    }
});

function stderrFor(unchanged = false, relink = false) {
    const counts = unchanged
        ? { objects_reused: 2, links: relink ? 1 : 0, reused_links: relink ? 0 : 1 }
        : { objects_compiled: 2, links: 1 };
    const warmLink = relink ? "linked (inputs changed)" : "reused";
    return (unchanged
        ? `load: reused checked source manifest;\nsummary: check reused; C 2 reused, 0 generated; objects 2 reused, 0 compiled; link ${warmLink}\n`
        : "object unit.c: compiled; input changed\nsummary: check checked; C 0 reused, 2 generated; objects 0 reused, 2 compiled; link linked (cold cache)\n")
        + JSON.stringify({ kind: "zeo.timings.v1", success: true, total_seconds: 0.4,
            phases_seconds: { check: 0.1, link: unchanged && !relink ? 0 : 0.1 }, counts });
}

function editCycleStderr(name: string, fault?: Fault) {
    const unchanged = name === "unchanged";
    const linked = !unchanged || fault === "warm-relink";
    const compiled = unchanged ? 0 : name === "fresh" || fault === "broad-private-edit" ? 2 : 1;
    const reused = (name === "private-edit" && fault === "changed-private-unit-count" ? 3 : 2) - compiled;
    const outcome = linked !== (fault === "wrong-link-explanation") ? "linked (inputs changed)" : "reused";
    const timing = JSON.stringify({
        kind: "zeo.timings.v1", success: true, total_seconds: 0.4,
        phases_seconds: { check: 0.1, link: 0.1, native_compile: fault !== "wrong-compile-duration" && compiled ? 0.1 : 0 },
        counts: { objects_compiled: compiled + Number(fault === "wrong-compile-counter"), objects_reused: reused,
            links: Number(linked), reused_links: Number(!linked) },
    });
    const explained = `summary: check checked; C ${reused} reused, ${compiled} generated; objects ${reused} reused, ${compiled} compiled; link ${outcome}\n`;
    if (fault === "missing-trace") return explained + timing;
    const phase = (calls: number) => ({ wall_ns: Number(calls > 0), calls, child_samples: calls, child_missing: 0 });
    const compilePhase = phase(compiled);
    const linkPhase = phase(Number(linked || (unchanged && fault === "hidden-warm-link")));
    const trace = JSON.stringify({
        kind: "zeo.build.trace.v1", success: true, complete: true, critical_path_wall_ns: 10,
        object_hits: reused, object_misses: compiled, link_hits: Number(!linked), link_misses: Number(linked),
        peak_native_compiles_in_flight: Number(compiled > 0), native_compiles_cancelled: 0,
        phases: { compile_c: compilePhase, ...(fault === "missing-link-phase" ? {} : { link: linkPhase }),
            other: { wall_ns: 10 - compilePhase.wall_ns - (fault === "missing-link-phase" ? 0 : linkPhase.wall_ns) } },
    });
    return explained + timing + "\n" + trace;
}

function fixture(t: TestContext, fault?: Fault, editCycle = false) {
    const directory = scratch(t);
    const sequence = scenarios(sourceText, guideText, "input checksum", editCycle);
    const seed = join(directory, "seed" + exeSuffix);
    writeFileSync(seed, "seed bytes");
    const binary = join(directory, "bin/zeo-dev" + exeSuffix);
    const cache = join(directory, "cache");
    for (const [name, content] of [[identity, sourceText], [guide, guideText]]) {
        const path = join(directory, "source", name);
        mkdirSync(dirname(path), { recursive: true });
        writeFileSync(path, content);
    }
    const samples: Sample[] = [];
    const calls: string[] = [];
    const env = { ZEO_TOOLCHAIN_CACHE_DIR: join(directory, "toolchains"), ZEO_BUILD_TRACE: "0" };
    let built: typeof sequence[number] | undefined;
    const result = (exit: number | null, stdout = "", extras = {}) => ({ exit, seconds: 0.5, stdout, stderr: "", ...extras });
    const run = (steps = sequence) => runSamples(directory, seed, digest(seed), steps, samples, async (name, argv, timeout, childEnv) => {
        calls.push(name);
        if (editCycle && name.endsWith("-check")) {
            assert.deepEqual(argv, [seed, ...checkArgs]);
            assert.equal(childEnv, env);
            const fresh = name === "fresh-check";
            if (fresh) {
                assert(!existsSync(cache));
                mkdirSync(join(directory, "check-cache", "check-definitions-v1"), { recursive: true });
            }
            const views = fault === "missing-test-view" ? ["production"] : ["production", "tests"];
            return result(0, views.map(mode => JSON.stringify({
                kind: "zeo.check.cache.v1", mode,
                prior: fresh && fault !== "unexpected-check-cache" ? "missing" : name === "private-edit-check" ? "incompatible" : "loaded",
                eligible: 3, ineligible: 0,
                eligible_hits: name === "unchanged-check" ? (mode === "production" ? 4 : 2) : 0,
                eligible_checks: fault === "negative-check-count" ? -1 : fault === "missing-check-work" ? 0 : name === "unchanged-check" ? 2 : 6,
                stateful: fault === "stateful-count" ? 4 : 0, resolver_ns: 10, checker_ns: 10,
            })).join("\n"));
        }
        const scenario = sequence.find(step => step.name === name);
        if (scenario) {
            const stderr = editCycle ? editCycleStderr(name, fault) : stderrFor(name === "unchanged");
            const success = result(0, "", { stderr });
            assert.deepEqual(argv, [seed, ...buildArgs]);
            assert.equal(timeout, 10);
            if (editCycle) assert.deepEqual(childEnv, { ...env, ZEO_BUILD_TRACE: "1" });
            else assert.equal(childEnv, env);
            for (const [file, text] of Object.entries(scenario.edits)) {
                assert.equal(readFileSync(join(directory, "source", file), "utf8"), text);
            }
            if (name === "fresh") {
                mkdirSync(cache);
                writeFileSync(join(cache, "object"), "cached content");
                if (fault === "missing") return success;
                if (fault === "seed-copy") {
                    writeFileSync(binary, readFileSync(seed));
                    return success;
                }
            }
            if (name === "unchanged") {
                if (fault === "failed") return result(17);
                if (fault === "timeout") return result(null, "", { timeout: true });
                if (fault === "warm-relink") writeFileSync(binary, "relinked warm image");
                return success;
            }
            if ((fault === "stale-private" && name === "private-edit") || (fault === "stale-revert" && name === "revert")) {
                return success;
            }
            if (fault !== "wrong-public-identity" || name !== "public-edit") built = scenario;
            writeFileSync(binary, name === "revert" ? "fresh" : name);
            return success;
        }
        if (name.endsWith("-guide")) {
            assert.deepEqual(argv, ["./bin/zeo-dev" + exeSuffix, "guide", "--format", "json"]);
            assert(built);
            const staleGuide = fault === "stale-guide" && name === "public-edit-guide"
                || fault === "stale-guide-revert" && name === "revert-guide";
            return result(0, JSON.stringify({ schema_version: 1, topic: "overview", version: built.expected.version,
                language_surface: staleGuide ? "from-previous-build" : built.expected.language_surface }));
        }
        if (name.endsWith("-build-info")) {
            assert.deepEqual(argv, ["./bin/zeo-dev" + exeSuffix, "--build-info"]);
            assert(built);
            const { version, manifest_parser, language_surface } = built.expected;
            return result(0, [`zeo ${version}`, `manifest parser: ${manifest_parser}`, `language surface: ${language_surface}`,
                `executable: ${fault === "wrong-executable" ? seed : binary}`, ""].join("\r\n"));
        }
        if (name.endsWith("-probe-build")) {
            assert.equal(argv[0], "./bin/zeo-dev" + exeSuffix);
            assert(argv.includes("--no-cache"));
            assert(argv.includes("--runtime-checks"));
            assert(!argv.includes("--package-cache"));
            assert.equal(childEnv?.ZEO_TOOLCHAIN_CACHE_DIR, join(directory, "probe-toolchains"));
            assert.equal(childEnv?.ZEO_BUILD_TRACE, "0");
            writeFileSync(join(directory, argv[argv.indexOf("-o") + 1]), "program output");
            return result(0);
        }
        assert(name.endsWith("-probe-run"));
        return result(fault === "bad-probe" ? 0 : 42);
    }, 10, env, undefined, editCycle);
    return { run, samples, calls, directory, sequence, seed };
}

test("measures five builds with an unchanged output hit and a valid cached revert", async t => {
    const { run, samples, calls, directory, sequence } = fixture(t);
    const sourcePath = join(directory, "source", identity);
    await run();
    assert.deepEqual(samples.map(s => s.name), ["fresh", "unchanged", "private-edit", "public-edit", "revert"]);
    assert.deepEqual(samples.map(s => s.cache_before), ["absent", "populated", "populated", "populated", "populated"]);
    assert(samples.every(s => s.verified && s.smoke_exit === 42 && s.seconds === 0.5));
    assert.equal(samples[1].output_sha256, samples[0].output_sha256);
    assert.equal(samples[4].output_sha256, samples[0].output_sha256);
    assert(samples.every(s => s.guide_language_surface === s.expected_identity.language_surface));
    assert.equal(samples[1].reuse?.counts.objects_reused, 2);
    assert.equal(readFileSync(sourcePath, "utf8"), sequence[0].edits[identity]);
    assert.equal(readFileSync(join(directory, "source", guide), "utf8"), guideText);
    assert.equal(calls.length, 25);
});

test("traced edit cycle checks pristine sources and measures only three isolated check and build pairs", async t => {
    const { run, samples, calls, sequence } = fixture(t, undefined, true);
    assert.equal(sequence[0].edits[identity], sourceText);
    assert.equal(sequence[1].edits[identity], sourceText);
    assert.notEqual(sequence[2].edits[identity], sourceText);
    await run();
    assert.deepEqual(samples.map(sample => sample.name), ["fresh", "unchanged", "private-edit"]);
    assert.deepEqual(samples.map(sample => sample.check?.cache_before), ["absent", "populated", "populated"]);
    assert.deepEqual(samples[0].check?.stats?.map(view => [view.mode, view.eligible, view.eligible_checks]),
        [["production", 3, 6], ["tests", 3, 6]]);
    assert.deepEqual(samples.map(sample => sample.check?.stats?.map(view => view.eligible_hits)), [[0, 0], [4, 2], [0, 0]]);
    assert.deepEqual(samples[2].check?.stats?.map(view => view.prior), ["incompatible", "incompatible"]);
    assert.deepEqual(samples.map(sample => sample.trace?.peak_native_compiles_in_flight), [1, 0, 1]);
    for (const sample of samples) assert.equal(sample.work_failure, undefined, sample.name);
    assert.equal(calls.length, 18);
    assert(samples.every(sample => sample.verified && sample.check?.seconds === 0.5 && sample.seconds === 0.5));
});

test("new samples continue from the verified existing output", async t => {
    const { run, samples, sequence } = fixture(t, undefined, true);
    await run(sequence.slice(0, 2));
    await run(sequence.slice(2));
    assert.equal(samples[2].output_before_sha256, samples[1].output_sha256);
    assert(samples[2].verified);
});

test("a warm relink fails qualification after recording the private edit", async t => {
    const { run, samples, directory, seed } = fixture(t, "warm-relink", true);
    const inputs = join(directory, "packages");
    mkdirSync(inputs);
    const packageFile = join(inputs, "input.zeo");
    writeFileSync(packageFile, "locked contents");
    const packageHashes = { "packages/input.zeo": digest(packageFile) };
    const seedSha = digest(seed);
    await run();
    assert(samples.every(sample => sample.verified));
    assert.equal(samples[1].trace?.link_misses, 1);
    assert.match(samples[1].work_failure ?? "", /Unchanged build changed the output digest/);
    assert.equal(samples[2].name, "private-edit");
    assert.equal(samples[2].output_before_sha256, samples[1].output_sha256);
    let toolChecks = 0;
    const finish = () => verifyFinalInputs(directory, seed, seedSha, samples, {}, packageHashes, async () => { toolChecks++; });
    await assert.rejects(finish(), /Unchanged build changed the output digest/);
    assert.equal(toolChecks, 1);
    writeFileSync(packageFile, "changed contents");
    await assert.rejects(finish(), /Package contents changed during the benchmark/);
    writeFileSync(packageFile, "locked contents");
    writeFileSync(seed, "changed seed");
    await assert.rejects(finish(), /Seed changed during the benchmark/);
    writeFileSync(seed, "seed bytes");
    writeFileSync(join(directory, "source", guide), "changed guide");
    await assert.rejects(finish(), /Source tree changed during the benchmark/);
    assert.equal(toolChecks, 1);
});
test("traced edit cycle rejects missing measurements", async t => {
    await assert.rejects(fixture(t, "missing-trace", true).run(), /Expected successful build trace/);
    await assert.rejects(fixture(t, "unexpected-check-cache", true).run(), /Unexpected check cache load/);
    await assert.rejects(fixture(t, "negative-check-count", true).run(), /Invalid check cache record/);
    await assert.rejects(fixture(t, "stateful-count", true).run(), /Unexpected stateful check count/);
    await assert.rejects(fixture(t, "missing-check-work", true).run(), /Missing standalone check work/);
    await assert.rejects(fixture(t, "missing-test-view", true).run(), /Expected one production and one tests/);
    await assert.rejects(fixture(t, "missing-link-phase", true).run(), /Missing or invalid trace phase link/);
    await assert.rejects(fixture(t, "hidden-warm-link", true).run(), /Trace phase calls disagree with work counters for link/);
    await assert.rejects(fixture(t, "wrong-link-explanation", true).run(), /Trace and explanation disagree/);
    await assert.rejects(fixture(t, "wrong-compile-counter", true).run(), /Trace and timings disagree on compiled objects/);
    await assert.rejects(fixture(t, "wrong-compile-duration", true).run(), /Trace and timings disagree on phase duration for compile_c/);
});

test("traced private edit preserves the native unit count and compiles exactly one object", async t => {
    for (const [fault, failure] of [
        ["broad-private-edit", /Private edit did not compile exactly one native object/],
        ["changed-private-unit-count", /Native unit count changed/],
    ] as const) {
        const { run, samples } = fixture(t, fault, true);
        await run();
        assert.match(samples[2].work_failure ?? "", failure);
    }
});

const controls: [Fault, string, RegExp][] = [
    ["missing", "fresh", /Expected a nonempty regular executable/],
    ["seed-copy", "fresh", /copy of the seed/],
    ["stale-private", "private-edit", /Stale output after private-edit/],
    ["wrong-public-identity", "public-edit", /Unexpected executable identity after public-edit/],
    ["stale-revert", "revert", /Stale output after revert/],
    ["wrong-executable", "fresh", /reported a different executable/],
    ["failed", "unchanged", /unchanged exit 17/],
    ["timeout", "unchanged", /unchanged timed out/],
    ["bad-probe", "fresh", /fresh-probe-run exit 0/],
    ["stale-guide", "public-edit", /Stale guide language surface after public-edit/],
    ["stale-guide-revert", "revert", /Stale guide language surface after revert/],
];
for (const [fault, scenario, diagnostic] of controls) {
    test(`rejects ${fault} and stops after the failed sample`, async t => {
        const { run, samples } = fixture(t, fault);
        await assert.rejects(run(), diagnostic);
        assert.equal(samples.at(-1)?.name, scenario);
        assert.equal(samples.at(-1)?.verified, false);
        assert(samples.slice(0, -1).every(s => s.verified));
        if (fault === "timeout") assert.equal(samples.at(-1)?.build_timed_out, true);
    });
}

test("requires stable edit anchors and distinct scenario identities", () => {
    const [fresh, unchanged, privateEdit, publicEdit, revert] = scenarios(sourceText, guideText, "input checksum");
    assert.deepEqual(fresh.edits, unchanged.edits);
    assert.deepEqual(fresh.edits, revert.edits);
    assert.equal(privateEdit.edits[guide], guideText);
    assert(publicEdit.edits[identity].includes("pub fn language_surface(marker: Text<'static>)"));
    assert(publicEdit.edits[guide].includes(`build_identity.language_surface("${publicEdit.expected.language_surface}")`));
    assert.notEqual(privateEdit.expected.manifest_parser, fresh.expected.manifest_parser);
    assert.notEqual(publicEdit.expected.language_surface, privateEdit.expected.language_surface);
    assert.throws(() => scenarios(sourceText.replace("language_surface(),", "other(),"), guideText, "input checksum"),
        /Self-build edit anchor changed/);
});

test("Git archive input bytes agree with autocrlf enabled and disabled", async t => {
    const directory = scratch(t);
    const checkout = join(directory, "repo");
    mkdirSync(checkout);
    const git = async (...args: string[]) => {
        const result = await command(["git", ...args], 20, undefined, undefined, { cwd: checkout });
        assert.equal(result.exit, 0, result.stderr);
    };
    await git("init", "-q");
    const runtimeFile = "integer.c";
    writeFileSync(join(checkout, runtimeFile), "/* a tracked C fixture */\nint answer = 42;\n");
    await git(...archiveConfig, "add", runtimeFile);
    await git("-c", "user.name=Benchmark Test", "-c", "user.email=benchmark@example.test", "-c", "commit.gpgsign=false",
        "-c", "core.hooksPath=.git/no-hooks", "commit", "-qm", "add archive fixture");
    const hashes = [];
    for (const config of ["true", "false"]) {
        const archive = join(directory, config + ".tar");
        await git("-c", "core.autocrlf=" + config, "-c", "core.eol=crlf", ...archiveConfig,
            "archive", "--format=tar", "--output", archive, "HEAD", runtimeFile);
        hashes.push(digest(archive));
        const unpacked = join(directory, config);
        mkdirSync(unpacked);
        assert.equal((await command(["tar", "-xf", archive, "-C", unpacked], 20)).exit, 0);
        assert.equal(digest(join(unpacked, runtimeFile)), digest(join(checkout, runtimeFile)));
    }
    assert.equal(hashes[0], hashes[1]);
});

test("mixed-case cache limits and overrides cannot escape scratch isolation", () => {
    const parent = { Zeo_Cache_Max_Bytes: "8", zeo_cache_max_entries: "1", ZEO_CACHE_MAX_BYTES: "9",
        Ccache_Disable: "0", zeo_toolchain_cache_dir: "external", Path: "tools",
        zeo_native_jobs: "32", ZEO_NATIVE_COMPILE_CHILD: "1", Zeo_Build_Trace: "1",
        zeo_build_trace_progress: "1", zeo_build_trace_resources: "1" };
    const env = buildEnvironment(parent, "scratch");
    assert.deepEqual(Object.keys(env).sort(), ["CCACHE_DISABLE", "Path", "TEMP", "TMP", "TMPDIR",
        "ZEO_BUILD_TRACE", "ZEO_BUILD_TRACE_PROGRESS", "ZEO_BUILD_TRACE_RESOURCES", "ZEO_TOOLCHAIN_CACHE_DIR"]);
    assert.equal(env.CCACHE_DISABLE, "1");
    assert.equal(env.ZEO_BUILD_TRACE, "0");
    assert.equal(env.ZEO_BUILD_TRACE_PROGRESS, "0");
    assert.equal(env.ZEO_BUILD_TRACE_RESOURCES, "0");
    assert.equal(env.ZEO_TOOLCHAIN_CACHE_DIR, join("scratch", "toolchains"));
});

test("cache evidence distinguishes build work, reuse and link fallback", () => {
    const hit = cacheEvidence(stderrFor(true));
    assert.equal(hit.counts.reused_links, 1);
    assert.equal(hit.link, "reused");
    assert(hit.checked_manifest_reused);
    const cold = cacheEvidence(stderrFor());
    assert.equal(cold.counts.links, 1);
    assert.equal(cold.link, "linked (cold cache)");
    assert.equal(cold.phases_seconds.link, 0.1);
    assert.equal(cold.object_miss_reasons["input changed"], 1);
    const mixed = cacheEvidence("specialization instance.c: compiled; input changed\n" + stderrFor());
    assert.equal(mixed.object_miss_reasons["input changed"], 2);
    assert.throws(() => cacheEvidence("success without any timings"), /Expected one zeo.timings.v1/);
    assert.throws(() => cacheEvidence(stderrFor().replace('"objects_compiled":2', '"objects_compiled":"unknown"')),
        /Invalid self-build timing counters/);
    assert.throws(() => cacheEvidence(JSON.stringify({ kind: "zeo.timings.v1", success: true, counts: { source_files: 1 },
        total_seconds: 0.4, phases_seconds: { check: 0.1 } })),
        /Expected cache or rebuild evidence for the native link/);
});

test("tool environment reports fingerprints and refuses script cache wrappers", async t => {
    const raw = join(scratch(t), "sdk-path");
    const env = { INCLUDE: raw, CPATH: raw, MACOSX_DEPLOYMENT_TARGET: "12.0", CFLAGS: "-O1", CCACHE_DISABLE: "1" };
    const initial = nativeEnvironmentFingerprint(env);
    assert.deepEqual(initial, nativeEnvironmentFingerprint({ ...env, UNRELATED_VARIABLE: raw }));
    for (const name of ["INCLUDE", "CPATH", "MACOSX_DEPLOYMENT_TARGET", "CFLAGS"]) {
        assert.notEqual(initial.sha256, nativeEnvironmentFingerprint({ ...env, [name]: "changed" }).sha256);
    }
    assert(!JSON.stringify(initial).includes("sdk-path"));
    const script = raw + exeSuffix;
    writeFileSync(script, "#!/bin/sh\nexec ccache cc \"$@\"\n", { mode: 0o755 });
    assert.throws(() => directNativeTool(script), /native tool binary/);
    assert.equal(directNativeTool(process.execPath), process.execPath);
    for (const shim of ["cc", "clang", "gcc"]) {
        assert.equal(await appleCompiler("/usr/bin/" + shim, async name => {
            assert.equal(name, shim);
            return "/apple-toolchain/usr/bin/clang";
        }), "/apple-toolchain/usr/bin/clang");
    }
    assert.equal(await appleCompiler(process.execPath, async () => assert.fail("unexpected xcrun probe")), process.execPath);
});

test("stages only locked package versions and rejects a linked subtree", t => {
    const directory = scratch(t);
    const from = join(directory, "original");
    const lockPath = join(repo, "compiler/package.lock");
    for (const [name, version] of [["zeo-core", "0.2.7"], ["zeo-std", "0.2.11"], ["zeo-std", "9.9.9"]]) {
        const path = join(from, "zeo", name, version);
        mkdirSync(path, { recursive: true });
        writeFileSync(join(path, "package.toml"), name + ":" + version);
    }
    const to = join(directory, "snapshot");
    stageLockedPackages(lockPath, from, to);
    assert.equal(readFileSync(join(to, "zeo/zeo-std/0.2.11/package.toml"), "utf8"), "zeo-std:0.2.11");
    assert(!existsSync(join(to, "zeo/zeo-std/9.9.9")));
    symlinkSync(join(from, "zeo/zeo-std/9.9.9"), join(from, "zeo/zeo-std/0.2.11/link"), "junction");
    const bad = join(directory, "rejected");
    assert.throws(() => stageLockedPackages(lockPath, from, bad), /regular files or directories/);
    assert(!existsSync(join(bad, "zeo/zeo-std/0.2.11/link")));
});

test("interrupted staging terminates its subprocess, removes scratch and writes a failed report", { timeout: 25_000 }, async t => {
    const directory = scratch(t);
    const output = join(directory, "out");
    const script = join(directory, "stage-control.mjs");
    writeFileSync(script, `
        import { mkdirSync, writeFileSync } from "node:fs";
        import { join } from "node:path";
        import { runInScratch, stagePackages } from ${JSON.stringify(new URL("../../../src/self-host/self_build.ts", import.meta.url).href)};
        import { command, runCli } from ${JSON.stringify(new URL("../../../src/shared/harness.ts", import.meta.url).href)};
        const output = process.argv[2];
        await runCli(true, () => runInScratch(output, { status: "running", failure: null, scratch_retained: false }, [], async scratch => {
            await stagePackages(async (name, argv, deadline) => {
                if (name !== "stage-packages" || deadline !== 120 || !argv[1].endsWith("self_build_packages.ts")) throw Error("unexpected staging protocol");
                const packages = join(scratch, "packages");
                mkdirSync(packages);
                writeFileSync(join(packages, "partial"), "partial staged content");
                const staging = command([process.execPath, "-e", "setInterval(() => {}, 1000)"], 20,
                    undefined, undefined, { cwd: scratch, recordInterrupt: true });
                process.send("staging started");
                return staging;
            }, "lock", "package-cache", "packages", {});
        }));
    `);
    const child = spawn(process.execPath, [script, output], { stdio: ["ignore", "ignore", "inherit", "ipc"], windowsHide: true });
    t.after(() => { if (child.exitCode === null) child.kill(); });
    const closed = once(child, "close");
    const [message] = await Promise.race([once(child, "message"), closed]);
    assert.equal(message, "staging started");
    child.send("benchmark-interrupt");
    const [exit] = await closed;
    assert.equal(exit, 130);
    const report = JSON.parse(readFileSync(join(output, "report.json"), "utf8"));
    assert.equal(report.status, "failed");
    assert.match(report.failure, /^stage-packages interrupted/);
    assert(!existsSync(join(output, "scratch")));
});
