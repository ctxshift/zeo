import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { copyFileSync, cpSync, existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { cpus, release } from "node:os";
import { dirname, join, resolve } from "node:path";
import { capture, readTrace, traceEnvironment, validBuild } from "./build_trace.ts";
import { cli, digest, integer, newDirectory, runCli, sha256 } from "../shared/harness.ts";
import { pairedRuntimeInputs, selfBuildSourceInputs, stagedRuntimeInputs } from "../shared/input_identity.ts";
import { repositoryRoot } from "../shared/paths.ts";
import { stageRuntimeRoot } from "../shared/runtime_inputs.ts";

await runCli(import.meta.main, async () => {
    const args = cli("msvc_warm_self_build.ts --baseline PATH --candidate PATH --baseline-cache DIR --candidate-cache DIR --package-cache DIR --temp DIR --toolchain-cache DIR --image PATH --output NEW_DIR [--samples COUNT] [--notes TEXT] [--proof-reuse]", {
        "proof-reuse": { type: "boolean" },
        baseline: { type: "string" }, candidate: { type: "string" },
        "baseline-cache": { type: "string" }, "candidate-cache": { type: "string" },
        "package-cache": { type: "string" }, temp: { type: "string" },
        "toolchain-cache": { type: "string" }, image: { type: "string" }, output: { type: "string" },
        samples: { type: "string", default: "2" }, notes: { type: "string" },
    });
    if (!args) return 0;
    assert.equal(process.platform, "win32");
    assert.equal(process.arch, "x64");
    const samples = integer(args.required("samples"));
    assert.ok(samples > 0, "samples must be positive");
    const path = (option: string) => resolve(args.required(option));
    const baseline = path("baseline");
    const candidate = path("candidate");
    const baselineCache = path("baseline-cache");
    const candidateCache = path("candidate-cache");
    const target = path("image");
    const output = path("output");
    assert.notEqual(baselineCache.toLowerCase(), candidateCache.toLowerCase());
    assert.ok([baseline, candidate].every(compiler => compiler.toLowerCase() !== target.toLowerCase()));
    newDirectory(output);
    const runtimeRoot = stageRuntimeRoot(join(output, "runtime-inputs"));
    const env = traceEnvironment(true, false, false);
    for (const key of Object.keys(env)) {
        if (["CC", "ZEO_NATIVE_JOBS", "ZEO_NATIVE_COMPILE_CHILD", "ZEO_CACHE_MAX_BYTES", "ZEO_CACHE_MAX_ENTRIES"].includes(key.toUpperCase())) delete env[key];
    }
    const temp = path("temp");
    const toolchainCache = path("toolchain-cache");
    Object.assign(env, {
        TMP: temp, TEMP: temp, TMPDIR: temp, ZEO_TOOLCHAIN_CACHE_DIR: toolchainCache,
        ZEO_CACHE_MAX_BYTES: "2147483648", ZEO_CACHE_MAX_ENTRIES: "65536",
    });
    const options = ["compiler/package.toml", "--target", "zeo-dev", "--locked", "--package-cache", path("package-cache"),
        "--runtime-root", runtimeRoot, "-o", target, "--profile", "iteration", "--runtime-checks", "on",
        "--float-mode", "strict", "--linker", "system", "--timings", "--explain"];
    const cl = execFileSync("where.exe", ["cl.exe"], { encoding: "utf8", env, windowsHide: true }).trim().split(/\r?\n/)[0];
    const toolchain = () => [digest(cl), digest(join(dirname(cl), "link.exe"))];
    const revision = () => execFileSync("git", ["rev-parse", "HEAD"], { cwd: repositoryRoot, encoding: "utf8" }).trim();
    const powerScheme = () => execFileSync("powercfg.exe", ["/GetActiveScheme"], { encoding: "utf8", windowsHide: true }).trim();
    const sourceInputs = JSON.stringify(selfBuildSourceInputs());
    const runtimeInputs = pairedRuntimeInputs(repositoryRoot);
    writeFileSync(join(output, "runtime-inputs.json"), JSON.stringify(runtimeInputs));
    writeFileSync(join(output, "source-inputs.json"), sourceInputs);
    const rows = [];
    const receipt = join(output, "receipt.json");
    const report = { baseline: digest(baseline), candidate: digest(candidate), source: revision(),
        sourceInputSha256: sha256(sourceInputs), sourceVerified: false, tools: toolchain(),
        release: release(), cpu: cpus()[0].model, logicalCpus: cpus().length,
        powerScheme: powerScheme(), notes: args.values.notes ?? null,
        cacheMaxBytes: env.ZEO_CACHE_MAX_BYTES, cacheMaxEntries: env.ZEO_CACHE_MAX_ENTRIES,
        cwd: repositoryRoot, temp, toolchainCache, options, samples, rows };
    assert.notEqual(report.baseline, report.candidate);
    const save = () => writeFileSync(receipt, JSON.stringify(report, null, 2) + "\n");
    const checkSource = () => {
        assert.deepEqual(stagedRuntimeInputs(runtimeRoot), runtimeInputs, "staged runtime inputs changed");
        assert.equal(revision(), report.source, "Git revision changed during the run");
        assert.equal(sha256(JSON.stringify(selfBuildSourceInputs())), report.sourceInputSha256,
            "compiler or runtime source inputs changed during the run");
    };
    save();

    const run = async (name: string, compiler: string, cache: string, known: string, setup = false) => {
        if (!setup) copyFileSync(known, target);
        const expectedImage = existsSync(target) ? digest(target) : undefined;
        const directory = join(output, name);
        mkdirSync(directory);
        const argv = [compiler, "build", ...options, "--cache-dir", cache];
        checkSource();
        const result = await capture(argv, directory, 1500, env, repositoryRoot);
        const stderr = readFileSync(result.stderr, "utf8");
        assert.ok(validBuild(result), stderr.split(/\r?\n/).filter(line => !line.startsWith("{")).slice(-8).join("\n").slice(-4000));
        checkSource();
        const trace = await readTrace(result.stderr);
        assert.ok(trace);
        const timingsLine = stderr.split(/\r?\n/).find(line => line.startsWith('{"kind":"zeo.timings.v1"'));
        assert.ok(timingsLine);
        const { counts } = JSON.parse(timingsLine);
        const image = digest(target);
        const warm = trace.frontend_cache_hits === 1 && trace.object_hits > 0 && trace.object_misses === 0 &&
            trace.link_hits === 1 && trace.link_misses === 0 && image === expectedImage && !counts.cache_entries_evicted;
        rows.push({ name, setup, warm, seconds: result.wall_seconds, image, argv, trace, counts });
        save();
        console.log(`${name} ${result.wall_seconds.toFixed(3)} s, ${trace.phases.preprocess.child_samples} preprocessors, ${trace.object_hits} object hits, ${trace.link_hits} link hits`);
        const probe = join(directory, "build-info");
        mkdirSync(probe);
        const info = await capture([target, "--build-info"], probe, 10, env, repositoryRoot);
        assert.ok(validBuild(info), info.stderr);
        assert.match(readFileSync(info.stdout, "utf8"), /manifest parser:/);
        if (setup) copyFileSync(target, known);
        else assert.ok(warm, `warm gates failed for ${name}`);
        return warm;
    };

    const baseImage = join(output, "baseline-image.exe");
    const candidateImage = join(output, "candidate-image.exe");
    if (await run("baseline-control", baseline, baselineCache, baseImage, true)) {
        rows[0].setup = false;
        save();
    } else {
        await run("baseline-1", baseline, baselineCache, baseImage);
    }
    if (!existsSync(candidateCache)) cpSync(baselineCache, candidateCache, { recursive: true });
    await run("candidate-prime", candidate, candidateCache, candidateImage, true);
    await run("candidate-1", candidate, candidateCache, candidateImage);
    for (let sample = 2; sample <= samples; ++sample) {
        await run(`baseline-${sample}`, baseline, baselineCache, baseImage);
        await run(`candidate-${sample}`, candidate, candidateCache, candidateImage);
    }
    checkSource();
    assert.equal(powerScheme(), report.powerScheme, "active Windows power scheme changed during the run");
    assert.deepEqual(toolchain(), report.tools);
    assert.equal(digest(baseline), report.baseline);
    assert.equal(digest(candidate), report.candidate);
    const base = rows.filter(row => !row.setup && row.name.startsWith("baseline-"));
    const optimized = rows.filter(row => !row.setup && row.name.startsWith("candidate-"));
    assert.equal(base.length, samples);
    assert.equal(optimized.length, samples);
    if (args.flags.has("proof-reuse")) {
        for (const { counts, trace } of optimized) {
            assert.ok(counts.c_units > 0);
            assert.equal(trace.msvc_generated_proof_hits, counts.c_units);
            assert.equal(trace.msvc_generated_preprocesses, 0);
            assert.equal(trace.msvc_generated_transcript_bytes, 0);
        }
    }
    assert.ok([...base, ...optimized].every(row => row.trace.object_hits === base[0].trace.object_hits),
        "qualified samples reused different native workloads");
    assert.ok(Math.max(...optimized.map(row => row.seconds)) < Math.min(...base.map(row => row.seconds)),
        "qualified warm sample ranges overlap");
    report.sourceVerified = true;
    save();
    return 0;
});
