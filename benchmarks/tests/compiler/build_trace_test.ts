import assert from "node:assert/strict";
import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { capture, readTrace, traceEnvironment, validBuild } from "../../src/build/build_trace.ts";
import { cli, digest, integer, newDirectory, runCli, UsageError } from "../../src/shared/harness.ts";

type Trace = NonNullable<Awaited<ReturnType<typeof readTrace>>>;

function counts(trace: Trace, expected: [number, number, number, number]) {
    assert.deepEqual([trace.object_hits, trace.object_misses, trace.link_hits, trace.link_misses], expected);
}

async function main(): Promise<number> {
    const config = cli("tests/compiler/build_trace_test.ts --compiler PATH --output DIR [--timeout SECONDS]", {
        compiler: { type: "string" }, output: { type: "string" }, timeout: { type: "string", default: "60" },
    });
    if (!config) return 0;
    const compiler = resolve(config.required("compiler"));
    const output = resolve(config.required("output"));
    const timeout = integer(config.required("timeout"));
    if (timeout < 1 || timeout > 2_147_483) throw new UsageError("invalid timeout");
    newDirectory(output);
    const source = join(output, "example.zeo");
    writeFileSync(source, "fn identity<T>(input:T)->T { return move input; }\nfn main()->i32 { return identity::<i32>(42); }\n");
    const build = async (name: string, cache: string, input: string[], enabled: boolean, status: number, oracle?: number) => {
        const directory = join(output, name);
        newDirectory(directory);
        const executable = join(output, `${cache}-program${process.platform === "win32" ? ".exe" : ""}`);
        const cacheOptions = input.includes("--no-cache") ? [] : ["--cache-dir", join(output, `${cache}-cache`)];
        const command = [compiler, "build", ...input, "--profile", "iteration", "--runtime-checks", "on", "--linker", "system",
            ...cacheOptions, "--timings", "-o", executable];
        console.error(`Build trace regression ${name}`);
        const environment = traceEnvironment(enabled, enabled, true);
        if (process.platform === "win32") environment.VSLANG = "1033";
        const result = await capture(command, directory, timeout, environment);
        assert.equal(result.timedOut, false, result.stderr);
        assert.equal(result.launchError, undefined, result.stderr);
        assert.equal(result.exit, status, result.stderr);
        const stderr = readFileSync(result.stderr, "utf8");
        const legacy = stderr.split(/\r?\n/).find(line => line.startsWith('{"kind":"zeo.timings.v1",'));
        assert.ok(legacy, result.stderr);
        assert.equal(JSON.parse(legacy).success, status === 0);
        const trace = await readTrace(result.stderr);
        if (enabled) {
            assert.match(stderr, /zeo build trace: started/);
            assert.ok(trace, result.stderr);
            assert.equal(trace.success, status === 0);
            assert.ok(trace.peak_compiler_resident_bytes);
        } else {
            assert.equal(trace, null);
            assert.doesNotMatch(stderr, /zeo build trace:/);
        }
        if (oracle !== undefined) {
            assert.ok(validBuild(result));
            const runDirectory = join(directory, "oracle");
            newDirectory(runDirectory);
            const executed = await capture([executable], runDirectory, timeout, process.env);
            assert.equal(executed.timedOut, false, executed.stderr);
            assert.equal(executed.exit, oracle, executed.stderr);
        }
        return { trace, executable };
    };
    const minimal = join(output, "minimal.zeo");
    writeFileSync(minimal, "fn main()->i32 { return 42; }\n");
    const { trace: minimalTrace } = await build("minimal", "minimal", [minimal, "--no-cache"], true, 0, 42);
    assert.ok(minimalTrace);
    // One function, the header bindings pass and the layout collection pass.
    assert.equal(minimalTrace.phases.lower.calls, 3);

    const deepFixture = join(output, "deep-fixture");
    newDirectory(deepFixture);
    const deepSource = join(deepFixture, "main.zeo");
    const deepManifest = join(deepFixture, "package.toml");
    const depth = 96;
    const sum = Array.from({ length: depth }, () => "x").join(" + ");
    const rightDepth = 32;
    const difference = "x - (".repeat(rightDepth - 1) + "x" + ")".repeat(rightDepth - 1);
    const branches = Array.from({ length: 120 }, (_, i) => `if x == ${i} { ${i} } else `).join("");
    writeFileSync(deepSource, `fn sum(x: i32) -> i32 { return ${sum}; }
fn difference(x: i32) -> i32 { return ${difference}; }
fn pick(x: i32) -> i32 { const value = ${branches}{ -1 }; return value; }
fn main() -> i32 {
    if pick(0) != 0 || pick(119) != 119 || pick(120) != -1 { return 1; }
    return sum(1) + difference(1);
}
`);
    writeFileSync(deepManifest, `manifest-version = 1
[package]
name = "deep-emission"
version = "0.1.0"
source-root = "."
[targets.fixture]
kind = "executable"
root-module = ""
`);
    const deepLogs = join(output, "deep-emit");
    newDirectory(deepLogs);
    const deepC = join(output, "deep.c");
    const deepEmit = await capture([compiler, "emit-c", deepSource, "-o", deepC,
        "--profile", "debug", "--runtime-checks", "on", "--float-mode", "strict"],
        deepLogs, timeout, traceEnvironment(true, false, false));
    assert.equal(deepEmit.timedOut, false, deepEmit.stderr);
    assert.equal(deepEmit.exit, 0, deepEmit.stderr);
    assert.ok(existsSync(deepC));
    await build("deep-package", "deep", [deepManifest, "--target", "fixture"], true, 0, depth);

    const { trace: cold } = await build("cold", "traced", [source], true, 0, 42);
    assert.ok(cold);
    assert.ok(cold.generated_files && cold.generated_bytes);
    assert.equal(cold.frontend_cache_misses, 1);
    counts(cold, [0, 2, 0, 1]);
    assert.ok(cold.executable_bytes && cold.retained_cache_bytes && cold.sampled_peak_scratch_bytes);
    for (const phase of ["load", "parse", "check", "specialize", "lower", "emit_c", "cache_lookup", "compile_c", "link", "publish", "toolchain"]) {
        assert.ok(cold.phases[phase].calls, phase);
    }
    assert.equal(cold.phases.compile_c.child_samples, 2);
    if (process.platform === "win32" && !process.env.CC) {
        // The two generated units preprocess in one batch per pass.
        assert.equal(cold.phases.preprocess.child_samples, 2);
    }
    const { trace: warm, executable } = await build("warm", "traced", [source], true, 0, 42);
    assert.ok(warm);
    assert.equal(warm.frontend_cache_hits, 1);
    assert.equal(warm.generated_files, 0);
    assert.equal(warm.phases.compile_c.calls, 0);
    if (process.platform === "win32" && !process.env.CC) {
        assert.equal(warm.msvc_generated_proof_hits, 2);
        assert.equal(warm.msvc_generated_preprocesses, 0);
        assert.equal(warm.phases.preprocess.calls, 0);
        assert.equal(warm.phases.preprocess.child_samples, 0);
    }
    assert.ok(warm.phases.cache_validate.calls);
    counts(warm, [2, 0, 1, 0]);
    assert.equal(existsSync(join(output, "control-cache")), false);
    await build("off-cold", "control", [source], false, 0, 42);
    await build("off-warm", "control", [source], false, 0, 42);
    const previous = digest(executable);
    writeFileSync(source, "fn main()->i32 { return missing; }\n");
    const { trace: failed } = await build("failed", "traced", [source], true, 1);
    assert.ok(failed?.phases.check.calls);
    assert.equal(failed.phases.compile_c.calls, 0);
    assert.match(readFileSync(join(output, "failed", "stderr.log"), "utf8"), /missing/);
    assert.equal(digest(executable), previous);

    const fixture = join(output, "native-fixture");
    newDirectory(join(fixture, "src", "app"));
    newDirectory(join(fixture, "native", "a"));
    newDirectory(join(fixture, "native", "b"));
    const manifest = join(fixture, "package.toml");
    writeFileSync(manifest, `manifest-version = 1
common-sources = ["native/a/value.c", "native/b/value.c"]
[package]
name = "trace-fixture"
version = "0.1.0"
source-root = "src"
[targets.fixture]
kind = "executable"
root-module = "app"
`);
    writeFileSync(join(fixture, "src", "app", "main.zeo"), `extern C fn left() -> i32;
extern C fn right() -> i32;
fn main() -> i32 { unsafe { return left() + right(); } }
`);
    const native = join(fixture, "native", "a", "value.c");
    const left = (value: number) => `static const volatile unsigned char payload[131072] = {1};\nint left(void) { return ${value} + payload[0]; }\n`;
    writeFileSync(native, left(19));
    writeFileSync(join(fixture, "native", "b", "value.c"), "int right(void) { return 22; }\n");
    const input = [manifest, "--target", "fixture"];
    const { trace: nativeCold } = await build("native-cold", "native", input, true, 0, 42);
    assert.ok(nativeCold);
    counts(nativeCold, [0, 3, 0, 1]);
    const labels = nativeCold.slow_units.filter(unit => unit.unit.endsWith("value.c"));
    assert.equal(labels.length, 2);
    assert.equal(new Set(labels.map(unit => unit.unit)).size, 2);
    assert.equal(new Set(labels.map(unit => unit.unit_id)).size, 2);
    const { trace: nativeWarm } = await build("native-warm", "native", input, true, 0, 42);
    assert.ok(nativeWarm);
    counts(nativeWarm, [3, 0, 1, 0]);
    assert.ok(nativeWarm.executable_bytes && nativeWarm.executable_bytes > 131072);
    // A preserved Windows output never enters staging. Measure the staged
    // image on the cold build and on POSIX, which restores a warm image.
    for (const staged of process.platform === "win32" ? [nativeCold] : [nativeCold, nativeWarm]) {
        assert.ok(staged.executable_bytes && staged.executable_bytes > 131072);
        assert.ok(staged.sampled_peak_scratch_bytes && staged.sampled_peak_scratch_bytes >= staged.executable_bytes);
        assert.ok(staged.scratch_samples && staged.scratch_samples >= 3);
        assert.ok(staged.phases.publish.calls > 0);
    }
    if (process.platform === "win32") {
        assert.ok(nativeWarm.sampled_peak_scratch_bytes && nativeWarm.sampled_peak_scratch_bytes > 0);
        assert.ok(nativeWarm.scratch_samples && nativeWarm.scratch_samples >= 2);
        assert.equal(nativeWarm.scratch_failed_samples, 0);
        assert.equal(nativeWarm.phases.publish.calls, 0);
        assert.ok(nativeWarm.phases.toolchain.calls >= 4);
        const { trace: noCache } = await build("native-no-cache", "native-no-cache", [...input, "--no-cache"], true, 0, 42);
        assert.ok(noCache);
        counts(noCache, [0, 3, 0, 1]);
        // The generated unit and both native units each preprocess and replay.
        assert.equal(noCache.phases.preprocess.calls, 6);
        assert.equal(noCache.phases.cache_validate.calls, 3);
        assert.equal(noCache.phases.cache_validate.child_samples, 0);
    }
    writeFileSync(native, left(20));
    const { trace: edited } = await build("native-edited", "native", input, true, 0, 43);
    assert.ok(edited);
    counts(edited, [2, 1, 0, 1]);
    return 0;
}

await runCli(import.meta.main, main);
