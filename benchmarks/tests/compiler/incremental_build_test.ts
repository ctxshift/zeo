import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { existsSync, mkdirSync, readFileSync, readdirSync, statSync, unlinkSync, utimesSync, watch, writeFileSync } from "node:fs";
import { basename, join, resolve } from "node:path";
import { capture, readTrace, traceEnvironment } from "../../src/build/build_trace.ts";
import { cli, digest, integer, newDirectory, runCli, UsageError } from "../../src/shared/harness.ts";
import { repositoryRoot } from "../../src/shared/paths.ts";
import { runBuildImageIdentity } from "./build_image_identity.ts";
import { runPosixCompilerPath } from "./posix_compiler_path.ts";
import { runFreshFrontend, runMsvcBatchPaths, runScaledIncremental } from "./scaled_incremental.ts";

const implementations = `private fn inc(value: i32) -> i32 { return value + 1; }
pub fn adjust(value: i32) -> i32 { _ = value; return inc(20); }
pub inline fn inline_value() -> i32 { return 2; }
pub fn constant() -> i32 { return 3; }
pub struct Payload { value: i32 }
pub fn payload() -> Payload { return Payload { value: 4 }; }
`;
const independent = `use intrinsic.task as task;

private fn inc(value: i32) -> i32 { return value + 1; }

struct First { value: i32 }
impl First {
    pub fn amount(self: &Self) -> i32 { return self.value + OFFSET - 6; }
}
struct Second { value: i32 }
impl Second {
    pub fn amount(self: &Self) -> i32 { return self.value + 2; }
}
pub static OFFSET: i32 = 7;

pub fn steady(value: i32) -> i32 {
    var result = value;
    for unused in 0..2 {
        _ = unused;
        result = inc(result);
        if result < 0 { break; }
    }
    return result;
}
pub fn pick<T>(value: &T) -> i32 { _ = value; return 2; }
async fn child(value: i32) -> i32 {
    await task.suspend();
    return value;
}
pub async fn worker(value: i32) -> i32 {
    _ = await child(0);
    return await child(value);
}
`;
const entry = `use intrinsic.task as task;
use intrinsic;

fn main() -> i32 {
    const future = worker(2);
    var storage = task.storage(worker);
    const running = task.start(&mut storage, move future);
    const argument: i32 = 2;
    const first = First { value: 3 };
    const second = Second { value: 3 };
    return adjust(20) + steady(6) + pick::<i32>(&argument) + inline_value()
        + intrinsic.comptime.eval(constant()) + payload().value + task.run(move running)
        + 2 * first.amount() + second.amount() + OFFSET - 20;
}
`;

type Trace = NonNullable<Awaited<ReturnType<typeof readTrace>>>;
type Sample = {
    checkSeconds: number;
    buildSeconds: number;
    counts: Record<string, number>;
    trace: Trace;
    imageDigest?: string;
    index?: string;
    units?: Record<string, string>;
};

function diagnostics(stderr: string) {
    return stderr.split(/\r?\n/).filter(line => line !== "" &&
        !line.startsWith("zeo build trace:") && !line.startsWith('{"kind":"zeo.'));
}

function codegenIndex(cache: string) {
    const directory = join(cache, "codegen");
    const names = readdirSync(directory).filter(name => name.endsWith(".index"));
    assert.equal(names.length, 1, "expected one generated C index for the selected build");
    return join(directory, names[0]);
}

function generatedUnits(cache: string, path: string, requireAll = true) {
    const index = readFileSync(path, "utf8").trimEnd().split("\n");
    const units: Record<string, string> = {};
    for (const line of index) {
        const [tag, , label, sha] = line.split("\t");
        if (tag !== "unit") continue;
        assert.match(sha, /^[a-f0-9]{64}$/);
        const artifact = join(cache, "generated", sha + ".c");
        if (!requireAll && !existsSync(artifact)) continue;
        assert.equal(digest(artifact), sha);
        const logical = label.startsWith("spec:") ? label : label.slice(label.lastIndexOf("/") + 1);
        assert.ok(!Object.hasOwn(units, logical), label);
        units[logical] = sha;
    }
    if (requireAll) assert.equal(Object.keys(units).length, 4);
    return units;
}

function watchStage(parent: string, observe: (file: string | null) => void, recursive = true) {
    if (process.platform === "win32") return watch(parent, { recursive }, (_, file) => observe(file));

    // Unix notifications can miss short-lived staging files before publication.
    const existing = new Set(readdirSync(parent));
    const probe = setInterval(() => {
        for (const stage of readdirSync(parent)) {
            if (existing.has(stage)) continue;
            if (!recursive) {
                observe(stage);
                return;
            }
            if (!stage.startsWith(".zeo-build-")) continue;
            observe(stage);
            let entries: string[];
            try {
                entries = readdirSync(join(parent, stage));
            } catch (error) {
                if ((error as NodeJS.ErrnoException).code === "ENOENT") continue;
                throw error;
            }
            for (const entry of entries) observe(join(stage, entry));
        }
    }, 1);
    return { close: () => clearInterval(probe) };
}

async function main() {
    const config = cli("tests/compiler/incremental_build_test.ts --compiler PATH --output DIR --work DIR [--timeout SECONDS] [--scaled | --fresh-frontend | --msvc-batch-paths | --linux-image-identity | --posix-compiler-path] [--baseline-compiler PATH]", {
        compiler: { type: "string" }, output: { type: "string" }, work: { type: "string" },
        timeout: { type: "string", default: "45" },
        scaled: { type: "boolean" }, "fresh-frontend": { type: "boolean" },
        "baseline-compiler": { type: "string" }, "msvc-batch-paths": { type: "boolean" },
        "linux-image-identity": { type: "boolean" }, "posix-compiler-path": { type: "boolean" },
    });
    if (!config) return 0;
    const compiler = resolve(config.required("compiler"));
    const output = resolve(config.required("output"));
    const work = resolve(config.required("work"));
    const timeout = integer(config.required("timeout"));
    if (timeout < 1 || timeout > 2_147_483) throw new UsageError("invalid timeout");
    const baseline = config.values["baseline-compiler"];
    if (baseline && !config.flags.has("scaled") && !config.flags.has("fresh-frontend")) {
        throw new UsageError("--baseline-compiler requires --scaled or --fresh-frontend");
    }
    const modes = ["msvc-batch-paths", "scaled", "fresh-frontend", "linux-image-identity", "posix-compiler-path"];
    if (modes.filter(mode => config.flags.has(mode)).length > 1) throw new UsageError("choose one incremental build fixture");
    if (config.flags.has("msvc-batch-paths")) {
        await runMsvcBatchPaths(compiler, work, output, timeout);
        return 0;
    }
    newDirectory(output);
    newDirectory(work);
    if (config.flags.has("fresh-frontend")) {
        await runFreshFrontend(compiler, baseline && resolve(baseline), work, output, timeout);
        return 0;
    }
    if (config.flags.has("posix-compiler-path")) {
        await runPosixCompilerPath(compiler, work, output, timeout);
        return 0;
    }
    if (config.flags.has("linux-image-identity")) {
        await runBuildImageIdentity(compiler, work, output, timeout);
        return 0;
    }
    if (config.flags.has("scaled")) {
        await runScaledIncremental(compiler, baseline && resolve(baseline), work, output, timeout);
        return 0;
    }
    const cache = join(work, "cache");
    const suffix = process.platform === "win32" ? ".exe" : "";
    const image = join(work, "incremental" + suffix);
    const manifest = join(work, "package.toml");
    const implPath = join(work, "a.zeo");
    const independentPath = join(work, "z.zeo");
    writeFileSync(manifest, `manifest-version = 1
[package]
name = "incremental-fixture"
version = "0.1.0"
source-root = "."
[targets.fixture]
kind = "executable"
root-module = ""
`);
    writeFileSync(join(work, "main.zeo"), entry);
    writeFileSync(implPath, implementations);
    writeFileSync(independentPath, independent);
    const env = traceEnvironment(true, false, false);
    env.ZEO_CACHE_MAX_ENTRIES = "65536";
    delete env.ZEO_CACHE_MAX_BYTES;
    if (process.platform === "win32") env.VSLANG = "1033";
    const source = [manifest, "--target", "fixture", "--diagnostic-format=json"];
    const recorded: Record<string, Sample> = {};
    const invoke = async (directory: string, args: string[], exit: number | number[], environment = env, cwd = work) => {
        newDirectory(directory);
        const result = await capture(args, directory, timeout, environment, cwd);
        assert.equal(result.timedOut, false, result.stderr);
        assert.equal(result.launchError, undefined, result.stderr);
        const expected = typeof exit === "number" ? [exit] : exit;
        assert.ok(result.exit !== null && expected.includes(result.exit), readFileSync(result.stderr, "utf8"));
        return { ...result, text: readFileSync(result.stderr, "utf8") };
    };
    const buildOptions = (profile = "iteration") => [compiler, "build", ...source, "--profile", profile,
        "--runtime-checks", "on", "--float-mode", "strict", "--linker", "system", "--runtime-root", repositoryRoot, "--timings"];
    const expectInputRace = async (name: string, args: string[], mutation: {
        parent: string; file: string; contents: string; after: RegExp;
    }, environment = env, cwd = work) => {
        let changed = false;
        const observe = (file: string | null) => {
            if (!changed && file && mutation.after.test(file)) {
                writeFileSync(mutation.file, mutation.contents);
                changed = true;
            }
        };
        const watcher = watchStage(mutation.parent, observe);
        try {
            const rejected = await invoke(join(output, name), args, 1, environment, cwd);
            assert.ok(changed, "the input changed after consumption");
            assert.match(rejected.text, /"code":"E9000","severity":"error","message":"Zeo inputs changed during the build"/);
            assert.equal((await readTrace(rejected.stderr))?.success, false);
        } finally {
            watcher.close();
        }
    };
    const compare = async (name: string, status: number, retained = cache, profile = "iteration", pressure = false) => {
        console.error("Incremental build regression " + name);
        const logs = join(output, name);
        newDirectory(logs);
        const expectedExit = status === -1 ? 1 : 0;
        const check = await invoke(join(logs, "check"), [compiler, "check", ...source], expectedExit);
        const options = buildOptions(profile);
        const warm = await invoke(join(logs, "build"), [...options, "--cache-dir", retained, "-o", image], expectedExit);
        const id = Object.keys(recorded).length;
        const freshCache = join(work, "fc-" + id);
        const freshImage = join(work, "fb-" + id + suffix);
        const fresh = await invoke(join(logs, "fresh"), [...options, "--cache-dir", freshCache, "-o", freshImage],
            expectedExit, { ...env, ZEO_CACHE_MAX_ENTRIES: "65536" });
        assert.deepEqual(diagnostics(warm.text), diagnostics(fresh.text));
        assert.deepEqual(diagnostics(warm.text), diagnostics(check.text));
        if (status === -1) assert.match(check.text, /"code":"E0301".*"message":"expected bool, found i32"/);
        const trace = await readTrace(warm.stderr);
        assert.ok(trace);
        const timingLine = warm.text.split(/\r?\n/).find(line => line.startsWith('{"kind":"zeo.timings.v1",'));
        assert.ok(timingLine);
        const sample: Sample = { checkSeconds: check.wall_seconds, buildSeconds: warm.wall_seconds,
            counts: JSON.parse(timingLine).counts, trace };
        recorded[name] = sample;
        if (status !== -1) {
            await invoke(join(logs, "run"), [image], status);
            await invoke(join(logs, "fresh-run"), [freshImage], status);
            const oracleIndex = codegenIndex(freshCache);
            const expected = generatedUnits(freshCache, oracleIndex);
            sample.index = join(retained, "codegen", basename(oracleIndex));
            if (!pressure || existsSync(sample.index)) {
                sample.units = generatedUnits(retained, sample.index, !pressure);
                for (const [unit, sha] of Object.entries(sample.units)) assert.equal(sha, expected[unit], unit);
            }
            sample.imageDigest = digest(image);
        }
        writeFileSync(join(output, "samples.json"), JSON.stringify(recorded, null, 2) + "\n");
        return sample;
    };
    const counts = ({ trace }: Sample) => [trace.object_hits, trace.object_misses, trace.link_hits, trace.link_misses];
    const changedUnits = (before: Sample, after: Sample, expected: string[]) => {
        assert.ok(before.units && after.units);
        const previous = before.units;
        assert.deepEqual(Object.keys(after.units).filter(key => after.units?.[key] !== previous[key]).sort(), expected.sort());
    };

    const cold = await compare("cold", 42);
    assert.deepEqual(counts(cold), [0, 4, 0, 1]);
    assert.ok(cold.index);
    const oldIndex = readFileSync(cold.index);
    const warm = await compare("unchanged", 42);
    assert.deepEqual(counts(warm), [4, 0, 1, 0]);
    assert.equal(warm.trace.generated_files, 0);
    assert.equal(warm.imageDigest, cold.imageDigest);
    const reset = async (name: string) => {
        writeFileSync(implPath, implementations);
        writeFileSync(independentPath, independent);
        const restored = await compare(name, 42);
        assert.deepEqual(counts(restored), [4, 0, 1, 0]);
        assert.equal(restored.trace.generated_files, 0);
        assert.equal(restored.trace.phases.check.calls, 0);
        assert.equal(restored.imageDigest, cold.imageDigest);
        assert.equal(digest(lastObservation), coldObservation);
        return restored;
    };
    const uncached = join(work, "uncached" + suffix);
    await invoke(join(output, "nested-no-cache"), [...buildOptions(), "--no-cache", "-o", uncached], 0);
    await invoke(join(output, "nested-no-cache-run"), [uncached], 42);

    for (const limit of ["steps", "memory", "ms"]) {
        const evidence = join(output, "comptime-limit-" + limit);
        newDirectory(evidence);
        const args = [...buildOptions(), "--comptime-" + limit, "0"];
        const retained = await invoke(join(evidence, "warm"), [...args, "--cache-dir", cache, "-o", image], 1);
        const fresh = await invoke(join(evidence, "fresh"), [...args, "--cache-dir", join(work, "cl-" + limit),
            "-o", join(work, "cli-" + limit + suffix)], 1);
        assert.deepEqual(diagnostics(retained.text), diagnostics(fresh.text));
        assert.match(retained.text, /"code":"E0001"/);
        assert.equal((await readTrace(retained.stderr))?.frontend_cache_hits, 0);
        assert.equal(digest(image), cold.imageDigest);
    }
    assert.equal((await compare("restored-comptime-limits", 42)).trace.frontend_cache_hits, 1);

    const lastDirectory = join(cache, "source-manifests");
    const lastName = readdirSync(lastDirectory).find(name => name.endsWith(".last"));
    assert.ok(lastName);
    const lastObservation = join(lastDirectory, lastName);
    const coldObservation = digest(lastObservation);
    const identityCache = join(work, "changed-compiler-cache");
    const identityManifests = join(identityCache, "source-manifests");
    newDirectory(identityCache);
    newDirectory(identityManifests);
    const originalObservation = readFileSync(lastObservation, "utf8");
    const otherCompiler = originalObservation.slice(originalObservation.indexOf("\n") + 1)
        .replace(/^compiler\t[0-9a-f]{64}$/m, "compiler\t" + "0".repeat(64));
    assert.notEqual(otherCompiler, originalObservation.slice(originalObservation.indexOf("\n") + 1));
    writeFileSync(join(identityManifests, lastName),
        "zeo-manifest-v2\t" + createHash("sha256").update(otherCompiler).digest("hex") + "\n" + otherCompiler);
    const changedCompiler = await invoke(join(output, "changed-compiler-identity"), [...buildOptions(),
        "--explain", "--cache-dir", identityCache, "-o", join(work, "changed-compiler" + suffix)], 0);
    assert.match(changedCompiler.text, /check: compiler changed/);

    const checks = join(work, "checks");
    newDirectory(checks);
    const monolithic = join(checks, "async");
    newDirectory(monolithic);
    const monolithicManifest = join(monolithic, "package.toml");
    writeFileSync(monolithicManifest, readFileSync(manifest, "utf8").replace('"executable"', '"static-library"'));
    writeFileSync(join(monolithic, "main.zeo"), `use intrinsic.task as task;
async fn child(value: i32) -> i32 {
    await task.suspend();
    return value;
}
pub async fn worker(value: i32) -> i32 {
    _ = await child(0);
    return await child(value);
}
export C fn answer() -> i32 {
    const future = worker(42);
    var storage = task.storage(worker);
    const running = task.start(&mut storage, move future);
    return task.run(move running);
}
`);
    const monolithicOutput = join(monolithic, "c");
    await invoke(join(output, "monolithic-nested-emit"), [compiler, "emit-c", monolithicManifest, "-o", monolithicOutput,
        "--target", "fixture", "--cache-dir", join(monolithic, "cache")], 0, env, repositoryRoot);
    const monolithicText = readFileSync(join(monolithicOutput, "program.c"), "utf8");
    assert.match(monolithicText, /child_0/);
    assert.match(monolithicText, /child_1/);
    const permissionDir = join(checks, "permission-project");
    newDirectory(permissionDir);
    const permissionPath = join(permissionDir, "main.zeo");
    const permissionCache = join(work, "permission-cache");
    const permissionImage = join(work, "permission" + suffix);
    const permissionProgram = "struct Value { value: i32 } fn main() -> i32 { const v = Value { value: 42 }; return v.value; }";
    const permissionBuild = [compiler, "build", permissionPath, "--explain", "--runtime-root", repositoryRoot,
        "--cache-dir", permissionCache, "-o", permissionImage];
    writeFileSync(permissionPath, permissionProgram);
    await invoke(join(output, "permission-prime"), permissionBuild, 0);
    writeFileSync(permissionPath, permissionProgram.replace("struct Value", "local struct Value"));
    const permissionEdit = await invoke(join(output, "permission-edit"), permissionBuild, 0);
    assert.match(permissionEdit.text, /check: transfer changed/);
    await invoke(join(output, "permission-run"), [permissionImage], 42);


    const body = implementations.replace("return value + 1;", "const offset = 2; return value + offset;");
    writeFileSync(implPath, body);
    const edited = await compare("private-body", 43);
    assert.deepEqual(counts(edited), [3, 1, 0, 1]);
    assert.equal(edited.counts.c_units_emitted, 1);
    assert.equal(edited.counts.semantic_units_rechecked, 1);
    changedUnits(cold, edited, ["a.zeo"]);

    // Interrupt publication at the on-disk boundary between two complete indexes.
    // The checked source record is new and the generated index is intact but old.
    assert.ok(edited.index);
    writeFileSync(edited.index, oldIndex);
    const recovered = await compare("interrupted-index-publication", 43);
    assert.equal(recovered.trace.frontend_cache_hits, 0);
    assert.equal(recovered.trace.object_misses, 0);
    assert.equal(recovered.counts.checker_invocations, 1);

    await reset("private-revert");

    writeFileSync(independentPath, independent.replace("return value + 1;", "const offset = 2; return value + offset;"));
    const sameFile = await compare("private-body-before-symbols", 44);
    assert.deepEqual(counts(sameFile), [3, 1, 0, 1]);
    changedUnits(cold, sameFile, ["z.zeo"]);
    await reset("private-body-before-symbols-revert");

    const distinctHelper = "private fn distinct_helper() -> i32 { return 0; }";
    writeFileSync(independentPath, independent + distinctHelper + "\n");
    const appended = await compare("append-unrelated-private-function", 42);
    assert.equal(appended.counts.checker_invocations, 1);
    assert.deepEqual(counts(appended), [4, 0, 1, 0]);
    changedUnits(cold, appended, []);
    await reset("append-unrelated-private-function-revert");

    // Keep source line locations while moving the methods to later parser nodes.
    writeFileSync(independentPath, independent.replace("struct First", distinctHelper + " struct First"));
    const inserted = await compare("insert-unrelated-private-function", 42);
    assert.equal(inserted.counts.checker_invocations, 1);
    assert.deepEqual(counts(inserted), [4, 0, 1, 0]);
    changedUnits(cold, inserted, []);
    await reset("insert-unrelated-private-function-revert");

    writeFileSync(implPath, implementations.replace("adjust(value: i32)", "adjust(value: i64)"));
    const exported = await compare("exported-signature", 42);
    assert.equal(exported.trace.object_misses, 2);
    changedUnits(cold, exported, ["a.zeo", "main.zeo"]);
    const signatureBaseline = await reset("signature-revert");
    writeFileSync(implPath, implementations.replace("adjust(value: i32)", "adjust(value: bool)"));
    const rejected = await compare("invalid-signature", -1);
    assert.equal(rejected.trace.phases.compile_c.calls, 0);
    assert.equal(rejected.trace.phases.link.calls, 0);
    assert.equal(digest(image), signatureBaseline.imageDigest);
    assert.equal(digest(lastObservation), coldObservation);
    await reset("signature-recovery");

    writeFileSync(independentPath, independent.replace("_ = value; return 2;", "_ = value; return 3;"));
    const specialized = await compare("generic-body", 43);
    assert.equal(specialized.trace.object_misses, 1);
    assert.equal(specialized.counts.semantic_units_rechecked ?? 0, 0);
    assert.equal(specialized.counts.semantic_units_reused, cold.counts.semantic_units_rechecked);
    assert.equal(specialized.counts.generic_validations_reused ?? 0, 0);
    changedUnits(cold, specialized, ["spec:pick::<i32>"]);
    await reset("generic-revert");

    writeFileSync(implPath, implementations.replace("return 2;", "return 3;"));
    const inlined = await compare("inlined-body", 43);
    assert.equal(inlined.trace.object_misses, 2);
    changedUnits(cold, inlined, ["a.zeo", "main.zeo"]);
    await reset("inline-revert");

    writeFileSync(implPath, implementations.replace("return 3;", "return 4;"));
    const evaluated = await compare("comptime-result", 43);
    assert.equal(evaluated.trace.object_misses, 2);
    changedUnits(cold, evaluated, ["a.zeo", "main.zeo"]);
    await reset("comptime-revert");
    writeFileSync(implPath, implementations.replace("return 3;", "const answer = 3; return answer;"));
    const same = await compare("comptime-same-result", 42);
    assert.equal(same.trace.object_misses, 1);
    changedUnits(cold, same, ["a.zeo"]);
    await reset("same-result-revert");

    writeFileSync(implPath, implementations.replace("Payload { value: i32 }", "Payload { pad: i32, value: i32 }")
        .replace("Payload { value: 4 }", "Payload { pad: 0, value: 4 }"));
    const layout = await compare("observed-layout", 42);
    assert.equal(layout.trace.object_misses, 2);
    changedUnits(cold, layout, ["a.zeo", "main.zeo"]);
    await reset("layout-revert");

    writeFileSync(independentPath, independent.replace("    await task.suspend();\n    return value;",
        "    await task.suspend();\n    return value + 1;"));
    const sameFrame = await compare("same-frame-async-body", 43);
    assert.equal(sameFrame.trace.object_misses, 1);
    changedUnits(cold, sameFrame, ["z.zeo"]);
    assert.ok(sameFrame.counts.semantic_units_rechecked > 0);
    assert.ok(sameFrame.counts.semantic_units_rechecked < cold.counts.semantic_units_rechecked);
    await reset("same-frame-revert");
    writeFileSync(independentPath, independent.replace("return await child(value);", "return await child(value + 1);"));
    const changedAwait = await compare("same-frame-await-operand", 43);
    assert.equal(changedAwait.trace.object_misses, 1);
    changedUnits(cold, changedAwait, ["z.zeo"]);
    await reset("await-operand-revert");
    writeFileSync(independentPath, independent.replace("return await child(value);",
        "const held = value + 1; const result = await child(value); return result + held;"));
    const frame = await compare("observed-task-frame", 45);
    assert.equal(frame.trace.object_misses, 2);
    changedUnits(cold, frame, ["main.zeo", "z.zeo"]);
    await reset("frame-revert");

    assert.ok(cold.units);
    const cHash = cold.units["a.zeo"];
    writeFileSync(join(cache, "generated", cHash + ".c"), "corrupt C");
    const regenerated = await compare("corrupt-generated", 42);
    assert.deepEqual(counts(regenerated), [4, 0, 1, 0]);
    assert.equal(regenerated.counts.c_units_emitted, 1);
    assert.equal(regenerated.counts.checker_invocations, 1);
    assert.equal(regenerated.counts.parser_invocations, 1);
    assert.equal(regenerated.counts.parsed_source_files, 3);
    assert.equal(regenerated.counts.validated_source_files, 3);
    assert.equal(regenerated.counts.parsed_ast_hits, undefined);
    assert.ok(regenerated.trace.phases.parse.calls >= regenerated.counts.parsed_source_files);

    // An object without its sidecar models an interruption after object install.
    const sidecarCache = join(work, "sidecar-cache");
    await compare("prime-object-sidecar", 42, sidecarCache);
    const objectDir = join(sidecarCache, "objects");
    const sidecar = readdirSync(objectDir).find(name => name.endsWith(".sha256") &&
        existsSync(join(objectDir, name.slice(0, -".sha256".length) + ".obj")));
    assert.ok(sidecar);
    unlinkSync(join(objectDir, sidecar));
    assert.ok((await compare("missing-object-sidecar", 42, sidecarCache)).trace.object_misses > 0);

    const debug = await compare("debug-control", 42, cache, "debug");
    assert.ok(debug.index);
    assert.notEqual(debug.index, cold.index);
    writeFileSync(cold.index, readFileSync(debug.index));
    const profileRecovery = await compare("swapped-profile-index", 42);
    assert.equal(profileRecovery.trace.frontend_cache_hits, 0);
    assert.equal(profileRecovery.counts.checker_invocations, 1);
    changedUnits(cold, profileRecovery, []);

    const emitOptions = [compiler, "emit-c", manifest, "-o"];
    const emitFlags = ["--target", "fixture", "--profile", "iteration", "--runtime-checks", "on",
        "--float-mode", "strict", "--timings"];
    const beforeEmit = new Set(readdirSync(join(cache, "codegen")));
    const initialC = join(work, "emit1");
    const nextC = join(work, "emit2");
    await invoke(join(output, "emit-mode-control"), [...emitOptions, initialC, ...emitFlags, "--cache-dir", cache],
        0, env, repositoryRoot);
    const emitIndexes = readdirSync(join(cache, "codegen")).filter(name => !beforeEmit.has(name));
    assert.equal(emitIndexes.length, 1);
    writeFileSync(join(cache, "codegen", emitIndexes[0]), readFileSync(cold.index));
    const emitRecovery = await invoke(join(output, "swapped-mode-index"),
        [...emitOptions, nextC, ...emitFlags, "--cache-dir", cache], 0, env, repositoryRoot);
    const emitTrace = await readTrace(emitRecovery.stderr);
    assert.ok(emitTrace);
    assert.equal(emitTrace.frontend_cache_hits, 0);
    const cFiles = (dir: string) => readdirSync(dir).filter(name => name.endsWith(".c")).sort()
        .map(name => [name, digest(join(dir, name))]);
    assert.deepEqual(cFiles(nextC), cFiles(initialC));

    const entryPath = join(work, "main.zeo");
    const input = join(work, "value.txt");
    const inputOptions = ["--comptime-input", "PICK=" + input];
    const inputArtifacts = new Map<number, ReturnType<typeof cFiles>>();
    writeFileSync(entryPath, entry.replace("pick::<i32>(&argument)", "intrinsic.comptime.input.PICK()")
        .replace("const argument: i32 = 2;", ""));
    for (const [name, contents, exit, objects, links] of [
        ["input-prime", "2\n", 42, 1, 1],
        ["input-changed", "3\n", 43, 1, 1],
        ["input-same-result", "3\n\n", 43, 0, 0],
        ["input-revert", "2\n", 42, 0, 0],
    ] as const) {
        const dir = join(output, name);
        newDirectory(dir);
        writeFileSync(input, contents);
        const built = await invoke(join(dir, "build"), [...buildOptions(), ...inputOptions, "--cache-dir", cache, "-o", image], 0);
        const fresh = await invoke(join(dir, "fresh"), [...buildOptions(), ...inputOptions, "--no-cache", "-o", uncached], 0);
        assert.deepEqual(diagnostics(built.text), diagnostics(fresh.text));
        const trace = await readTrace(built.stderr);
        assert.ok(trace);
        assert.ok(trace.phases.check.calls);
        assert.equal(trace.object_misses, objects);
        assert.equal(trace.link_misses, links);
        await invoke(join(dir, "run"), [image], exit);
        await invoke(join(dir, "fresh-run"), [uncached], exit);
        const emitted = join(work, "emit-input-" + name);
        await invoke(join(dir, "emit"), [...emitOptions, emitted, ...emitFlags, ...inputOptions], 0, env, repositoryRoot);
        const artifacts = cFiles(emitted);
        const previous = inputArtifacts.get(exit);
        if (previous) assert.deepEqual(artifacts, previous);
        inputArtifacts.set(exit, artifacts);
    }
    const comptimeObservation = digest(lastObservation);
    const emittedUnit = /(?:^|[/\\])\.zeo-build-[^/\\]+[/\\]zeo_.*\.c$/;
    for (const [name, destination, cacheArgs] of [
        ["cached", image, ["--cache-dir", cache]],
        ["uncached", uncached, ["--no-cache"]],
    ] as const) {
        const prior = digest(destination);
        writeFileSync(input, "3\n");
        await expectInputRace("comptime-file-race-" + name,
            [...buildOptions(), ...inputOptions, ...cacheArgs, "-o", destination],
            { parent: work, file: input, contents: "4\n", after: emittedUnit });
        assert.equal(digest(destination), prior);
        assert.equal(digest(lastObservation), comptimeObservation);
        await invoke(join(output, "comptime-file-prior-" + name), [destination], 42);
    }
    const priorCOutput = join(work, "emit-input-input-revert");
    const priorC = cFiles(priorCOutput);
    writeFileSync(input, "3\n");
    await expectInputRace("comptime-file-race-emit",
        [...emitOptions, priorCOutput, ...emitFlags, ...inputOptions, "--diagnostic-format=json"],
        { parent: work, file: input, contents: "4\n", after: emittedUnit }, env, repositoryRoot);
    assert.deepEqual(cFiles(priorCOutput), priorC);
    assert.equal(digest(lastObservation), comptimeObservation);

    const recoveredInput = await invoke(join(output, "comptime-file-race-recovery"),
        [...buildOptions(), ...inputOptions, "--cache-dir", cache, "-o", image], 0);
    const freshInput = await invoke(join(output, "comptime-file-race-fresh"),
        [...buildOptions(), ...inputOptions, "--no-cache", "-o", uncached], 0);
    assert.deepEqual(diagnostics(recoveredInput.text), diagnostics(freshInput.text));
    await invoke(join(output, "comptime-file-race-recovered-run"), [image], 44);
    await invoke(join(output, "comptime-file-race-fresh-run"), [uncached], 44);

    writeFileSync(entryPath, entry);
    await reset("post-input-control");

    const race = join(output, "source-publication-race");
    newDirectory(race);
    const priorImage = digest(image);
    const priorObservation = digest(lastObservation);
    writeFileSync(implPath, body);
    writeFileSync(independentPath, independent + Array.from({ length: 200 }, (_, i) =>
        `fn padding_${i}(value: i32) -> i32 { const next = value + ${i}; return next; }\n`).join(""));
    let changed = false;
    const watcher = watchStage(work, file => {
        if (!changed && file && /(?:^|[/\\])\.zeo-build-[^/\\]+[/\\]zeo_.*\.c$/.test(file)) {
            writeFileSync(implPath, implementations);
            changed = true;
        }
    });
    try {
        const rejectedRace = await invoke(join(race, "build"), [...buildOptions(), "--cache-dir", cache, "-o", image], 1);
        assert.ok(changed, "the source changed after C emission started");
        assert.match(rejectedRace.text, /Zeo inputs changed during the build/);
        assert.equal(digest(image), priorImage);
        assert.equal(digest(lastObservation), priorObservation);
    } finally {
        watcher.close();
    }
    await reset("source-race-recovery");

    writeFileSync(implPath, body);
    const racePrime = await compare("warm-race-prime", 43);
    const warmPriorObservation = digest(lastObservation);
    writeFileSync(implPath, implementations);
    let changedOnRestore = false;
    const warmWatcher = watchStage(work, file => {
        if (!changedOnRestore && file && /(?:^|[/\\])\.zeo-build-[^/\\]+[/\\]zeo_.*\.c$/.test(file)) {
            writeFileSync(implPath, body);
            changedOnRestore = true;
        }
    });
    try {
        const rejected = await invoke(join(output, "warm-source-publication-race"),
            [...buildOptions(), "--cache-dir", cache, "-o", image], 1);
        assert.ok(changedOnRestore, "the source changed after retained C restoration started");
        assert.equal((await readTrace(rejected.stderr))?.frontend_cache_hits, 1);
        assert.match(rejected.text, /Zeo inputs changed during the build/);
        assert.equal(digest(image), racePrime.imageDigest);
        assert.equal(digest(lastObservation), warmPriorObservation);
        await invoke(join(output, "warm-race-original-image"), [image], 43);
    } finally {
        warmWatcher.close();
    }
    await reset("warm-source-race-recovery");

    const template = join(work, "template-project");
    const templateSources = join(template, "src");
    newDirectory(template);
    newDirectory(templateSources);
    const templateManifest = join(template, "package.toml");
    writeFileSync(templateManifest, readFileSync(manifest, "utf8").replace('source-root = "."', 'source-root = "src"') + `
[build-steps.generate]
tool = "zeo:template"
inputs = ["main.tpl", "included.txt"]
environment = ["VALUE"]
outputs = { generated = "main.tpl" }
`);
    writeFileSync(join(templateSources, "main.zeo"), "use generated; fn main() -> i32 { return generated.answer(); }");
    const templateFile = join(template, "main.tpl");
    const includedFile = join(template, "included.txt");
    const templateText = (base: number) =>
        `pub fn answer() -> i32 { return ${base} + {{env:VALUE}} + {{include:included.txt}}; }`;
    writeFileSync(templateFile, templateText(40));
    writeFileSync(includedFile, "0");
    const templateImage = join(template, "template" + suffix);
    const templateCache = join(template, "cache");
    const templateOptions = [compiler, "build", templateManifest, "--target", "fixture", "--diagnostic-format=json",
        "--runtime-root", repositoryRoot];
    const templateArgs = [...templateOptions, "--cache-dir", templateCache, "-o", templateImage];
    for (const [name, value, expected, hits] of [
        ["prime", "2 ", 42, 0],
        ["space", "2 ", 42, 1],
        ["tab-newline", "3\t\n", 43, 0],
        ["tab-newline-warm", "3\t\n", 43, 1],
        ["revert", "2 ", 42, 1],
    ] as const) {
        const built = await invoke(join(output, "template-" + name), templateArgs, 0, { ...env, VALUE: value });
        assert.equal((await readTrace(built.stderr))?.frontend_cache_hits, hits);
        await invoke(join(output, "template-run-" + name), [templateImage], expected);
    }


    // Staging starts after the resolver consumes the template files. Source
    // fingerprints leave the watcher time to edit before a driver could reread them.
    const padding = "// " + " ".repeat(64 * 1024) + "\n";
    for (let index = 0; index < 24; index++) {
        writeFileSync(join(templateSources, `padding_${index}.zeo`), padding);
    }
    const templateEnv = { ...env, VALUE: "2 " };
    const templateManifests = join(templateCache, "source-manifests");
    const templateLastName = readdirSync(templateManifests).find(name => name.endsWith(".last"));
    assert.ok(templateLastName);
    const templateLast = join(templateManifests, templateLastName);
    const templateFresh = join(template, "fresh" + suffix);
    let previousTemplateValue = 42;
    for (const [name, path, before, after, expected] of [
        ["include", includedFile, "1", "2", 44],
        ["template", templateFile, templateText(41), templateText(42), 46],
    ] as const) {
        const prior = digest(templateImage);
        const priorBaseline = digest(templateLast);
        writeFileSync(path, before);
        await expectInputRace("template-file-race-" + name, templateArgs,
            { parent: template, file: path, contents: after, after: /^\.zeo-build-[^/\\]+$/ }, templateEnv);
        assert.equal(digest(templateImage), prior);
        assert.equal(digest(templateLast), priorBaseline);
        await invoke(join(output, "template-file-prior-" + name), [templateImage], previousTemplateValue);
        const recovered = await invoke(join(output, "template-file-recovery-" + name), templateArgs, 0, templateEnv);
        const fresh = await invoke(join(output, "template-file-fresh-" + name),
            [...templateOptions, "--no-cache", "-o", templateFresh], 0, templateEnv);
        assert.deepEqual(diagnostics(recovered.text), diagnostics(fresh.text));
        await invoke(join(output, "template-file-recovered-run-" + name), [templateImage], expected);
        await invoke(join(output, "template-file-fresh-run-" + name), [templateFresh], expected);
        previousTemplateValue = expected;
    }

    for (const kind of ["c", "cpp"]) {
        const interop = join(work, "interop-" + kind);
        const interopCache = join(work, kind + "-cache");
        const interopImage = join(work, kind + "-program" + suffix);
        const adapterExtension = kind === "c" ? ".c" : ".cpp";
        const includePath = join(interop, "src", "native");
        newDirectory(interop);
        newDirectory(join(interop, "src", "app"));
        newDirectory(includePath);
        const interopManifest = join(interop, "package.toml");
        writeFileSync(interopManifest, `manifest-version = 1
[package]
name = "foreign-fixture"
version = "0.1.0"
source-root = "src"
[${kind}]
include-dirs = ["src/native"]
${kind === "c" ? 'sources = ["src/native/value.c"]' : ""}
[targets.fixture]
kind = "executable"
root-module = "app"
`);
        const mainPath = join(interop, "src", "app", "main.zeo");
        if (kind === "c") {
            writeFileSync(join(includePath, "value.h"), "int value(void);\n");
            writeFileSync(join(includePath, "value.c"), '#include "value.h"\nint value(void) { return 42; }\n');
            writeFileSync(mainPath, 'c import api from "value.h" { value; }\nfn main() -> i32 { unsafe { return api.value(); } }\n');
        } else {
            writeFileSync(join(includePath, "value.hpp"), "inline int value() { return 42; }\n");
            writeFileSync(mainPath, 'cpp import api from "value.hpp" { value; }\n' +
                "fn main() -> i32 { unsafe { return match api.value() { Result.Ok(value) => value, Result.Err(_) => 1 }; } }\n");
        }
        const interopFlags = ["--cache-dir", interopCache, "--timings"];
        for (const mode of ["first", "warm"]) {
            const step = kind + "-" + mode;
            const result = await invoke(join(output, "interop-build-" + step), [compiler, "build", interopManifest,
                "--runtime-root", repositoryRoot, "-o", interopImage, ...interopFlags], 0);
            const trace = await readTrace(result.stderr);
            assert.ok(trace);
            assert.equal(trace.frontend_cache_hits, 0);
            if (mode === "warm") {
                assert.equal(trace.object_misses, 0);
                assert.equal(trace.link_misses, 0);
            }
            await invoke(join(output, "interop-run-" + step), [interopImage], 42);
            const emitted = join(work, "emit-" + step);
            const emission = await invoke(join(output, "interop-emit-" + step), [compiler, "emit-c", interopManifest,
                "-o", emitted, ...interopFlags], 0, env, repositoryRoot);
            assert.equal((await readTrace(emission.stderr))?.frontend_cache_hits, 0);
            assert.ok(readdirSync(emitted).some(name => name.startsWith("zeo_header_") && name.endsWith(adapterExtension)));
        }
        assert.equal(readdirSync(join(interopCache, "codegen")).filter(name => name.endsWith(".index")).length, 0);
    }

    const records = join(work, "header-records");
    newDirectory(records);
    const recordsManifest = join(records, "package.toml");
    writeFileSync(recordsManifest, `manifest-version = 1
[package]
name = "header-records"
version = "0.1.0"
source-root = "."
[c]
include-dirs = ["."]
[targets.fixture]
kind = "executable"
root-module = ""
`);
    writeFileSync(join(records, "records.h"), "#include <stdint.h>\n" +
        "struct Small { int32_t value; };\nstruct Wide { int64_t value; };\n");
    writeFileSync(join(records, "main.zeo"), `use intrinsic;
c import small from "records.h" { value Small as Token; }
c import wide from "records.h" { value Wide as Token; }
fn bytes<T>() -> i32 { return intrinsic.num.assert_exact(i32, intrinsic.mem.size_of(T)); }
fn main() -> i32 { return bytes::<small.Token>() * 10 + bytes::<wide.Token>(); }
`);
    const recordsImage = join(work, "header-records-program" + suffix);
    await invoke(join(output, "header-records-build"), [compiler, "build", recordsManifest,
        "--cache-dir", join(work, "header-records-cache"), "--runtime-root", repositoryRoot, "-o", recordsImage], 0);
    await invoke(join(output, "header-records-run"), [recordsImage], 48);

    const macroRoot = join(work, "macro");
    const macroProject = join(macroRoot, "project");
    const macroCache = join(macroRoot, "cache");
    const macroImage = join(macroRoot, "program" + suffix);
    const macroManifest = join(macroProject, "package.toml");
    const macroHeader = join(macroProject, "src", "native", "value.h");
    newDirectory(join(macroProject, "src", "app"));
    newDirectory(join(macroProject, "src", "native"));
    writeFileSync(macroManifest, `manifest-version = 1
[package]
name = "macro-fixture"
version = "0.1.0"
source-root = "src"
[c]
include-dirs = ["src/native"]
[targets.fixture]
kind = "executable"
root-module = "app"
`);
    writeFileSync(macroHeader, "#define VALUE 42\n");
    writeFileSync(join(macroProject, "src", "app", "a.zeo"), 'c import api from "value.h" { macro VALUE; }\n' +
        "fn main() -> i32 { if api.VALUE == 42 { return 42; } return 43; }\n");
    writeFileSync(join(macroProject, "src", "app", "z.zeo"), Array.from({ length: 200 }, (_, i) =>
        `fn padding_${i}(value: i32) -> i32 { const next = value + ${i}; return next; }\n`).join(""));
    const macroBuild = [compiler, "build", macroManifest, "--runtime-root", repositoryRoot, "--timings"];
    let headerChanged = false;
    const macroWatcher = watchStage(macroRoot, path => {
        if (!headerChanged && path && /(?:^|[/\\])\.zeo-build-[^/\\]+[/\\]zeo_.*\.c$/.test(path)) {
            writeFileSync(macroHeader, "#define VALUE 43\n");
            headerChanged = true;
        }
    });
    try {
        const racingMacro = await invoke(join(output, "macro-edit-during-emission"),
            [...macroBuild, "--cache-dir", macroCache, "-o", macroImage], [0, 1]);
        assert.ok(headerChanged, "the header changed after the checker evaluated its macro");
        if (racingMacro.exit === 0) {
            await invoke(join(output, "macro-original-run"), [macroImage], 42);
        } else {
            assert.match(racingMacro.text, /Zeo inputs changed during the build/);
            assert.equal(existsSync(macroImage), false);
        }
    } finally {
        macroWatcher.close();
    }
    const macroWarm = await invoke(join(output, "macro-warm"), [...macroBuild, "--cache-dir", macroCache, "-o", macroImage], 0);
    assert.equal((await readTrace(macroWarm.stderr))?.frontend_cache_hits, 0);
    await invoke(join(output, "macro-warm-run"), [macroImage], 43);
    await invoke(join(output, "macro-fresh"), [...macroBuild, "--no-cache", "-o", macroImage], 0);
    await invoke(join(output, "macro-fresh-run"), [macroImage], 43);

    // Retention pressure may remove any rebuildable entry. The output still
    // agrees with a fresh build when the same edit meets an undersized cache.
    const pressured = join(work, "pressure-cache");
    env.ZEO_CACHE_MAX_ENTRIES = "24";
    const pressure = await compare("pressure-cold", 42, pressured, "iteration", true);
    assert.ok(pressure.counts.cache_entries_evicted > 0);
    writeFileSync(implPath, body);
    await compare("pressure-private-edit", 43, pressured, "iteration", true);

    const evictionCache = join(work, "eviction-cache");
    const evictionProject = join(work, "eviction-project");
    newDirectory(evictionProject);
    const evictionManifest = join(evictionProject, "package.toml");
    const evictionSource = join(evictionProject, "main.zeo");
    writeFileSync(evictionManifest, readFileSync(manifest));
    const values = join(evictionProject, "values");
    newDirectory(values);
    writeFileSync(join(values, "lib.zeo"), "pub enum Value { Symbol(i32), Empty }\npub enum Other { Symbol(i32) }\n");
    const matchSource = `use values as v;
fn main() -> i32 {
    return match v.Value.Symbol(42) {
        v.Value.Symbol(n) if n < 0 => -n,
        v . Value . /* comment */ Symbol(n) => n,
        v.Value.Empty => 0,
    };
}
`;
    writeFileSync(evictionSource, matchSource);
    const parsed = join(evictionCache, "parsed");
    mkdirSync(parsed, { recursive: true });
    const oldest = join(parsed, "a-old.bin");
    const sameAge = join(parsed, "z-old.bin");
    const newer = join(parsed, "b-new.bin");
    const temporary = join(parsed, "pending.tmp");
    for (const path of [newer, sameAge, oldest, temporary]) {
        writeFileSync(path, Buffer.alloc(path === newer ? 1 : 600 * 1024));
        const modified = path === newer ? 1_600_000_100 : 1_600_000_000;
        utimesSync(path, modified, modified);
    }
    const pinnedPdb = join(evictionCache, "links", "slot-prune-control.pdb");
    if (process.platform === "win32") {
        mkdirSync(join(evictionCache, "links"));
        writeFileSync(pinnedPdb, Buffer.alloc(600 * 1024));
        utimesSync(pinnedPdb, 1_599_999_900, 1_599_999_900);
    }
    const evictionImage = join(work, "eviction" + suffix);
    const evictionBuild = [compiler, "build", evictionManifest, "--target", "fixture", "--cache-dir", evictionCache,
        "--runtime-root", repositoryRoot, "--runtime-checks", "on", "--float-mode", "strict", "--timings", "-o", evictionImage];
    await invoke(join(output, "byte-pressure"), evictionBuild,
        0, { ...env, ZEO_CACHE_MAX_ENTRIES: "65536", ZEO_CACHE_MAX_BYTES: String(512 * 1024 * 1024) });
    assert.ok(existsSync(oldest), "the byte cap fits the primed cache and the fixtures");
    const retainedBytes = readdirSync(evictionCache, { recursive: true, withFileTypes: true })
        .filter(entry => entry.isFile() && entry.name !== "pending.tmp" && !/^slot-.*\.pdb$/i.test(entry.name))
        .reduce((sum, entry) => sum + statSync(join(entry.parentPath, entry.name)).size, 0);
    const evictUnderByteCap = await invoke(join(output, "byte-pressure-evict"), evictionBuild, 0,
        { ...env, ZEO_CACHE_MAX_ENTRIES: "65536", ZEO_CACHE_MAX_BYTES: String(retainedBytes - 300 * 1024) });
    assert.match(evictUnderByteCap.text, /"cache_entries_evicted":1[,}]/);
    const evictionTrace = await readTrace(evictUnderByteCap.stderr);
    assert.equal(evictionTrace?.frontend_cache_hits, 1);
    assert.equal(evictionTrace?.link_hits, 1);
    assert.equal(existsSync(oldest), false, "break equal modification times by path");
    assert.ok(existsSync(sameAge) && existsSync(newer) && existsSync(temporary));
    if (process.platform === "win32") assert.ok(existsSync(pinnedPdb), "retain the pinned link-slot PDB");
    await invoke(join(output, "byte-pressure-run"), [evictionImage], 42);
    const unguardedMatch = matchSource.replace(" if n < 0 => -n,", " => n,");
    for (const [name, text, code, message] of [
        ["unreachable-variant", unguardedMatch, "E0302", /unreachable match arm/],
        ["wrong-variant-owner", unguardedMatch.replace("v . Value . /* comment */ Symbol(n) => n,", "v . Other . /* comment */ Symbol(n) => n,"),
            "E0301", /expected ::Value, found ::Other/],
    ] as const) {
        writeFileSync(evictionSource, text);
        const rejected = await invoke(join(output, name),
            [compiler, "check", evictionManifest, "--target", "fixture", "--diagnostic-format=json"], 1);
        const [diagnostic] = JSON.parse(diagnostics(rejected.text).join("\n")).diagnostics;
        assert.equal(diagnostic.code, code);
        assert.match(diagnostic.message, message);
        assert.ok(diagnostic.primary.path.replaceAll("\\", "/").endsWith("/eviction-project/main.zeo"));
        assert.equal(diagnostic.primary.line, 5);
        assert.equal(diagnostic.primary.column, 9);
    }

    const edgeRoot = join(work, "edges");
    const edgeProject = join(edgeRoot, "project");
    newDirectory(edgeProject);
    const edgeManifest = join(edgeProject, "package.toml");
    writeFileSync(edgeManifest, readFileSync(manifest));
    writeFileSync(join(edgeProject, "main.zeo"), "fn main() -> i32 { return function_0(); }\n");
    // The parsed markers give the watcher time to change staging metadata
    // between C emission and the reader's first access to the edge list.
    for (let i = 0; i < 64; i++) {
        writeFileSync(join(edgeProject, `source_${i}.zeo`), `fn function_${i}() -> i32 { return ${42 + i}; }\n`);
    }
    for (const [name, field, value] of [
        ["valid-edge", 0, ""],
        ["edge-kind-256", 3, "256"],
        ["edge-kind-overflow", 3, "184467440737095516161"],
        ["edge-endpoint-malformed", 2, "bad"],
    ] as const) {
        const cacheName = "cache-" + name;
        const edgeCache = join(edgeRoot, cacheName);
        const edgeOutput = join(edgeRoot, "out-" + name);
        const evidence = join(output, name);
        newDirectory(evidence);
        let replaced = false;
        const parsed = join(edgeCache, "parsed");
        newDirectory(parsed);
        const observer = field ? watchStage(parsed, () => {
            if (replaced) return;
            const stage = readdirSync(edgeRoot).find(entry => entry.startsWith(".zeo-build-"));
            if (!stage) return;
            const meta = join(edgeRoot, stage, ".semantic-units");
            if (!existsSync(meta)) return;
            const original = readFileSync(meta, "utf8");
            const edge = /^edge\t\d+\t\d+\t\d+$/m.exec(original)?.[0];
            if (!edge) return;
            const columns = edge.split("\t");
            columns[field] = value;
            writeFileSync(meta, original.replace(edge, columns.join("\t")));
            writeFileSync(join(evidence, "mutation.txt"), edge + "\n" + columns.join("\t") + "\n");
            replaced = true;
        }, false) : undefined;
        try {
            await invoke(join(evidence, "emit"), [compiler, "emit-c", edgeManifest, "-o", edgeOutput, "--target", "fixture",
                "--cache-dir", edgeCache], 0, { ...env, ZEO_CACHE_MAX_ENTRIES: "65536" }, repositoryRoot);
            assert.equal(replaced, field !== 0);
            assert.equal(readdirSync(join(edgeCache, "codegen")).filter(path => path.endsWith(".index")).length, field ? 0 : 1);
            assert.ok(cFiles(edgeOutput).length > 0);
        } finally {
            observer?.close();
        }
    }
    return 0;
}

await runCli(import.meta.main, main);
