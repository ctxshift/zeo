import assert from "node:assert/strict";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { spawn } from "node:child_process";
import { once } from "node:events";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { test } from "node:test";
import type { TestContext } from "node:test";
import { pathToFileURL } from "node:url";
import { command, digest } from "../../benchmarks/harness.ts";
import { appleCompiler, archiveConfig, buildArgs, buildEnvironment, cacheEvidence, configureBenchmarkCompiler, directNativeTool, nativeEnvironmentFingerprint, runSamples, scenarios }
    from "../../benchmarks/self_build.ts";
import type { Sample } from "../../benchmarks/self_build.ts";
import { exeSuffix, repo } from "../../benchmarks/specialty.ts";
import { stageLockedPackages } from "../../benchmarks/self_build_packages.ts";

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
    | "wrong-executable" | "failed" | "timeout" | "bad-probe" | "stale-guide" | "stale-guide-revert";

function scratch(t: TestContext) {
    const directory = mkdtempSync(join(tmpdir(), "zeo-self-build-"));
    t.after(() => rmSync(directory, { recursive: true, force: true }));
    return directory;
}

function stderrFor(unchanged = false) {
    const counts = unchanged ? { objects_reused: 2, links: 0, reused_links: 1 } : { objects_compiled: 2, links: 1 };
    return (unchanged
        ? "load: reused checked source manifest;\nsummary: check reused; C 2 reused, 0 generated; objects 2 reused, 0 compiled; link reused\n"
        : "object unit.c: compiled; input changed\nsummary: check checked; C 0 reused, 2 generated; objects 0 reused, 2 compiled; link linked (cold cache)\n")
        + JSON.stringify({ kind: "zeo.timings.v1", success: true, counts });
}

function fixture(t: TestContext, fault?: Fault) {
    const directory = scratch(t);
    const sequence = scenarios(sourceText, guideText, "input checksum");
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
    const env = { ZEO_TOOLCHAIN_CACHE_DIR: join(directory, "toolchains") };
    let built: typeof sequence[number] | undefined;
    const result = (exit: number | null, stdout = "", extras = {}) => ({ exit, seconds: 0.5, stdout, stderr: "", ...extras });
    const run = () => runSamples(directory, seed, digest(seed), sequence, samples, async (name, argv, timeout, childEnv) => {
        calls.push(name);
        const scenario = sequence.find(step => step.name === name);
        if (scenario) {
            const success = result(0, "", { stderr: stderrFor(name === "unchanged") });
            assert.deepEqual(argv, [seed, ...buildArgs]);
            assert.equal(timeout, 10);
            assert.equal(childEnv, env);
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
            writeFileSync(join(directory, argv[argv.indexOf("-o") + 1]), "program output");
            return result(0);
        }
        assert(name.endsWith("-probe-run"));
        return result(fault === "bad-probe" ? 0 : 42);
    }, 10, env);
    return { run, samples, calls, directory, sequence };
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
        Ccache_Disable: "0", zeo_toolchain_cache_dir: "external", Path: "tools" };
    const env = buildEnvironment(parent, "scratch");
    assert.deepEqual(Object.keys(env).sort(), ["CCACHE_DISABLE", "Path", "TEMP", "TMP", "TMPDIR", "ZEO_TOOLCHAIN_CACHE_DIR"]);
    assert.equal(env.CCACHE_DISABLE, "1");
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
    assert.equal(cold.object_miss_reasons["input changed"], 1);
    const mixed = cacheEvidence("specialization instance.c: compiled; input changed\n" + stderrFor());
    assert.equal(mixed.object_miss_reasons["input changed"], 2);
    assert.throws(() => cacheEvidence("success without any timings"), /Expected one zeo.timings.v1/);
    assert.throws(() => cacheEvidence(stderrFor().replace('"objects_compiled":2', '"objects_compiled":"unknown"')),
        /Invalid self-build timing counters/);
    assert.throws(() => cacheEvidence(JSON.stringify({ kind: "zeo.timings.v1", success: true, counts: { source_files: 1 } })),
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
    const loading = (name: string) => JSON.stringify(pathToFileURL(join(repo, "benchmarks", name)).href);
    writeFileSync(script, `
        import { mkdirSync, writeFileSync } from "node:fs";
        import { join } from "node:path";
        import { runInScratch, stagePackages } from ${loading("self_build.ts")};
        import { command, runCli } from ${loading("harness.ts")};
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
