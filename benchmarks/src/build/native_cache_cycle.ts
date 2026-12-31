import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { copyFileSync, mkdirSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import { cpus, release } from "node:os";
import { dirname, join, resolve } from "node:path";
import { capture, readTrace, traceEnvironment, validBuild } from "./build_trace.ts";
import { cli, digest, integer, newDirectory, UsageError } from "../shared/harness.ts";
import { fixtureRoot } from "../shared/paths.ts";
import { stageRuntimeRoot } from "../shared/runtime_inputs.ts";
import { summarizeNativeCacheCycle } from "./native_cache_cycle_summary.ts";

const config = cli("native_cache_cycle.ts --baseline PATH --candidate PATH --output NEW_DIRECTORY [--samples COUNT] [--notes TEXT]", {
    baseline: { type: "string" }, candidate: { type: "string" }, output: { type: "string" },
    samples: { type: "string", default: "3" }, notes: { type: "string", default: "" },
});
if (!config) process.exit(0);
if (process.platform !== "win32" || process.arch !== "x64") {
    throw new UsageError("The native cache cycle requires an x64 Windows host with MSVC");
}
const samples = integer(config.required("samples"));
if (samples < 1) throw new UsageError("At least one sample is required");
const baseline = resolve(config.required("baseline"));
const candidate = resolve(config.required("candidate"));
const evidence = resolve(config.required("output"));
const workspace = join(evidence, "fixture");
newDirectory(evidence);
const runtimeRoot = stageRuntimeRoot(join(evidence, "runtime-inputs"));
mkdirSync(join(workspace, "src"), { recursive: true });
mkdirSync(join(workspace, "left"));
mkdirSync(join(workspace, "right"));
const env = traceEnvironment(true, false, false);
for (const key of Object.keys(env)) {
    if (["CC", "ZEO_NATIVE_JOBS", "ZEO_NATIVE_COMPILE_CHILD", "ZEO_CACHE_MAX_BYTES", "ZEO_CACHE_MAX_ENTRIES"].includes(key.toUpperCase())) delete env[key];
}
const pathKey = Object.keys(env).find(key => key.toUpperCase() === "PATH");
assert.ok(pathKey, "The MSVC toolchain needs a PATH");
const toolPath = env[pathKey];
delete env[pathKey];
env.PATH = toolPath;
env.VSLANG = "1033";
env.ZEO_TOOLCHAIN_CACHE_DIR = join(workspace, "toolchains");
const located = spawnSync("where.exe", ["cl.exe"], { encoding: "utf8", windowsHide: true, env });
assert.equal(located.status, 0);
const cl = located.stdout.trim().split(/\r?\n/)[0];
const link = join(dirname(cl), "link.exe");
const manifest = join(workspace, "package.toml");
writeFileSync(manifest, [
    "manifest-version = 1", 'common-sources = ["left/a.c", "right/b.c"]', "[package]",
    'name = "msvc-native-cycle"', 'version = "0.1.0"', 'source-root = "src"',
    "[targets.app]", 'kind = "executable"', 'root-module = ""', "",
].join("\n"));
writeFileSync(join(workspace, "src/main.zeo"), [
    "extern C fn left() -> i32;", "extern C fn right() -> i32;",
    "fn main() -> i32 { unsafe { return value() + left() + right(); } }", "",
].join("\n"));
const helperSource = join(workspace, "src/helper.zeo");
const writeHelper = (value: number) => writeFileSync(helperSource, "pub fn value() -> i32 { return " + value + "; }\n");
const left = join(workspace, "left/a.c");
const restore = (edited = false) => writeFileSync(left, '#include "number.h"\nint left(void) { return N' + (edited ? ' + 1' : '') + '; }\n');
writeFileSync(join(workspace, "left/number.h"), "#define N 12\n");
writeFileSync(join(workspace, "right/b.c"), "#include <stdint.h>\nint right(void) { return (int32_t)20; }\n");
const image = join(workspace, "cycle.exe");
const options = ["--profile", "iteration", "--runtime-checks", "on", "--float-mode", "strict",
    "--linker", "system", "--runtime-root", runtimeRoot, "--timings", "--explain", "-o", image];
const records = [];
const report = {
    platform: process.platform, arch: process.arch, release: release(), node: process.version,
    cpu: cpus()[0].model, logicalCpus: cpus().length, samples, notes: config.required("notes"),
    baseline: digest(baseline), candidate: digest(candidate), cl: digest(cl), link: digest(link), options, records,
};
const receipt = join(evidence, "receipt.json");
const save = () => writeFileSync(receipt, JSON.stringify(report, null, 2) + "\n");
const run = async (compiler: string, side: string, repetition: number | "bytes", childEnv: NodeJS.ProcessEnv, preprocLog?: string) => {
    restore();
    writeHelper(10);
    const cache = join(workspace, ["cache", side, repetition].join("-"));
    let priorImage;
    for (const [scenario, counts, expected] of [
        ["clean", [0, 4, 0, 1], 42], ["warm", [4, 0, 1, 0], 42], ["private-edit", [3, 1, 0, 1], 43],
        ["zeo-function-body-edit", [3, 1, 0, 1], 44], ["clean-oracle", [0, 4, 0, 1], 44],
    ] as const) {
        const logs = join(evidence, [side, repetition, scenario].join("-"));
        mkdirSync(logs);
        if (scenario === "private-edit") restore(true);
        if (scenario === "zeo-function-body-edit") writeHelper(11);
        const noCache = scenario === "clean-oracle";
        if (preprocLog) writeFileSync(preprocLog, "");
        const argv = [compiler, "build", manifest, "--target", "app",
            ...(noCache ? ["--no-cache"] : ["--cache-dir", cache]), ...options];
        const result = await capture(argv, logs, 100, childEnv, workspace);
        assert.ok(validBuild(result), readFileSync(result.stderr, "utf8").slice(-2500));
        const trace = await readTrace(result.stderr);
        assert.ok(trace, result.stderr);
        assert.deepEqual([trace.object_hits, trace.object_misses, trace.link_hits, trace.link_misses], counts);
        if (scenario === "warm") assert.equal(digest(image), priorImage);
        priorImage = digest(image);
        const runLogs = join(logs, "run");
        mkdirSync(runLogs);
        const observed = await capture([image], runLogs, 10, env, workspace);
        assert.equal(observed.timedOut, false);
        assert.equal(observed.exit, expected);
        const byteSamples = preprocLog && readFileSync(preprocLog, "utf8").trim().split(/\r?\n/)
            .map(row => row.split(" ").map(Number));
        if (byteSamples) {
            assert.equal(byteSamples.length, trace.phases.preprocess.child_samples);
            assert.ok(byteSamples.every(([units, bytes]) => units > 0 && bytes > 0 && Number.isSafeInteger(bytes)));
        }
        records.push({ side, repetition, scenario, argv, seconds: result.wall_seconds,
            preprocess: trace.phases.preprocess, compile: trace.phases.compile_c, link: trace.phases.link,
            validation: trace.phases.cache_validate, cache_counts: counts, executable_exit: observed.exit,
            image: priorImage, bytes: byteSamples && byteSamples.reduce((total, data) => total + data[1], 0),
            pass_units: byteSamples && byteSamples.reduce((total, data) => total + data[0], 0), byte_samples: byteSamples,
        });
        save();
        if (scenario === "private-edit") {
            const oracle = join(logs, "clean-oracle");
            mkdirSync(oracle);
            const direct = await capture([compiler, "build", manifest, "--target", "app", "--no-cache", ...options], oracle, 100, env, workspace);
            assert.ok(validBuild(direct), direct.stderr);
            const runOracle = join(oracle, "run");
            mkdirSync(runOracle);
            const output = await capture([image], runOracle, 10, env, workspace);
            assert.equal(output.exit, 43);
        }
    }
};

for (let iteration = 1; iteration <= samples; ++iteration) {
    const pair = iteration % 2 ? [[baseline, "base"], [candidate, "new"]] : [[candidate, "new"], [baseline, "base"]];
    for (const [compiler, name] of pair) await run(compiler, name, iteration, env);
}

const bin = join(workspace, "Hostx64", "x64");
mkdirSync(bin, { recursive: true });
const toolLogs = join(evidence, "tool");
mkdirSync(toolLogs);
const toolImage = join(bin, "cl.exe");
const helperRoot = join(fixtureRoot, "native-cache");
const ccResult = await capture([cl, "/nologo", "/std:c17", "/DZEO_NATIVE_CACHE_COUNT_I", "/Fe" + toolImage,
    join(helperRoot, "tool.c"), join(helperRoot, "count_i.c")], toolLogs, 100, env, workspace);
assert.ok(validBuild(ccResult), readFileSync(ccResult.stderr, "utf8"));
copyFileSync(toolImage, join(bin, "link.exe"));
for (const entry of readdirSync(dirname(cl), { withFileTypes: true })) {
    if (entry.isFile() && /\.(?:dll|config)$/i.test(entry.name)) copyFileSync(join(dirname(cl), entry.name), join(bin, entry.name));
}
const log = join(workspace, "preprocess-bytes.txt");
const measured = { ...env, PATH: bin + ";" + env.PATH, ZEO_TEST_PREPROCESS_BYTES: log,
    ZEO_TEST_REAL_CL: cl, ZEO_TEST_REAL_LINK: link };
for (const [compiler, name] of [[baseline, "base"], [candidate, "new"]]) await run(compiler, name, "bytes", measured, log);
summarizeNativeCacheCycle(receipt);
