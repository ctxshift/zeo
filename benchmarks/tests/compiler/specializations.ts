import assert from "node:assert/strict";
import { copyFileSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import { basename, join, resolve } from "node:path";
import { generate } from "../../fixtures/generators/generate.ts";
import { capture, readTrace, traceEnvironment } from "../../src/build/build_trace.ts";
import { specializationCensus } from "../../src/build/specialization_census.ts";
import { cli, digest, integer, newDirectory, runCli } from "../../src/shared/harness.ts";
import { benchmarkRoot, repositoryRoot } from "../../src/shared/paths.ts";

const manifest = (name: string, sourceRoot = ".", c = "") => `manifest-version = 1
${c}
[package]
name = "${name}"
version = "0.1.0"
source-root = "${sourceRoot}"
[targets.app]
kind = "executable"
root-module = ""
`;

const generic = `use intrinsic;

pub struct Small { value: i32 }
pub struct Twin { value: i32 }
pub struct Wide { value: i64 }
pub resource struct Owned { value: i32 }

pub fn score<T, comptime Bonus: i32>(value: &T) -> i32 {
    _ = value;
    const size = intrinsic.num.assert_exact(i32, intrinsic.mem.size_of(T));
    comptime if Bonus == 3 { return size + Bonus + 1; } else { return size + Bonus; }
}

pub fn relay<T>(value: T) -> T { return move value; }

pub fn target_mark<T>(value: &T) -> i32 {
    _ = value;
    comptime if intrinsic.comptime.is_aarch64() { return 7; } else { return 5; }
}
`;
const left = `pub fn left() -> i32 {
    const small = Small { value: 2 };
    const twin = Twin { value: 3 };
    return score::<Small, comptime 3>(&small) + score::<Small, comptime 3>(&small)
        + score::<Twin, comptime 3>(&twin);
}
`;
const right = `use intrinsic;

pub fn right() -> i32 {
    const small = Small { value: 2 };
    const wide = Wide { value: 4 };
    const owned = Owned { value: 6 };
    const returned = relay::<Owned>(move owned);
    const answer = returned.value;
    unsafe { intrinsic.ownership.assume_released(move returned); }
    return score::<Small, comptime 3>(&small) + score::<Small, comptime 6>(&small)
        + score::<Wide, comptime 3>(&wide) + relay::<i32>(answer) + target_mark::<Small>(&small);
}
`;
const unrelated = `private fn offset() -> i32 { return 2; }
pub fn extra() -> i32 { return offset(); }
pub fn steady() -> i32 { return 2; }
`;

type Census = ReturnType<typeof specializationCensus>;
type CheckStats = { mode: "production" | "tests"; prior: string; eligible_hits: number; eligible_checks: number };

function readSnapshot(cache: string) {
    const directory = join(cache, "codegen");
    const names = readdirSync(directory).filter(name => name.endsWith(".index"));
    assert.equal(names.length, 1, "use a clean cache as the snapshot oracle");
    const index = join(directory, names[0]);
    return { census: specializationCensus(cache, index), index };
}

function assertOwners(census: Census) {
    const { summary, instances } = census;
    assert.equal(summary.missingExternalDefinitions, 0);
    assert.equal(summary.duplicateExternalDefinitions, 0);
    assert.equal(summary.repeatedPrototypesInUnit, 0);
    for (const item of instances) {
        assert.equal(Object.values(item.units).reduce((sum, use) => sum + use.external, 0), 1, item.label);
    }
}

function checkIdentities(census: Census) {
    const { summary, instances } = census;
    assert.equal(summary.instances, 7);
    assertOwners(census);
    assert.equal(summary.inlineCopies, 0);
    const shared = instances.find(item => item.label.startsWith("score::<") && item.label.endsWith("::Small, i32=3>"));
    assert.ok(shared, JSON.stringify(instances.map(item => item.label)));
    const consumers = Object.values(shared.units).filter(use => !use.external && use.references > 0);
    assert.deepEqual(consumers.map(use => use.references).sort(), [1, 2]);
    for (const use of consumers) assert.equal(use.prototypes, 1);
    const score = instances.filter(item => item.label.startsWith("score::<"));
    assert.equal(score.length, 4);
    for (const type of ["Small", "Twin", "Wide"]) assert.ok(score.some(item => item.label.endsWith(`::${type}, i32=3>`)));
    assert.equal(instances.filter(item => item.label.startsWith("relay::<")).length, 2);
}

function diagnostics(output: string) {
    return output.split(/\r?\n/).filter(line => line.startsWith('{"diagnostics":'))
        .flatMap(line => JSON.parse(line).diagnostics as { code: string; message: string }[]);
}

await runCli(import.meta.main, async () => {
    const args = cli("specializations.ts --compiler PATH --output NEW_DIR --work NEW_DIR [--timeout 45] [--application]", {
        compiler: { type: "string" }, output: { type: "string" }, work: { type: "string" },
        timeout: { type: "string", default: "45" }, application: { type: "boolean" },
    });
    if (!args) return 0;
    const compiler = resolve(args.required("compiler"));
    const output = resolve(args.required("output"));
    const work = resolve(args.required("work"));
    const timeout = integer(args.required("timeout"));
    assert.ok(timeout > 0 && timeout <= 2_147_483);
    newDirectory(output);
    newDirectory(work);
    const suffix = process.platform === "win32" ? ".exe" : "";
    const checkIdentitySupported = process.platform !== "darwin";
    const env = { ...traceEnvironment(true, false, false), VSLANG: "1033" };
    const invoke = async (name: string, command: string[], expected = 0, environment = env, cwd = work) => {
        const directory = join(output, name);
        newDirectory(directory);
        const result = await capture(command, directory, timeout, environment, cwd);
        assert.equal(result.timedOut, false, result.stderr);
        assert.equal(result.launchError, undefined, result.stderr);
        const stderr = readFileSync(result.stderr, "utf8");
        const stdout = readFileSync(result.stdout, "utf8");
        const transcript = stdout + "\n" + stderr;
        const errors = transcript.split(/\r?\n/).filter(line => !line.startsWith('{"kind":"zeo.')).join("\n");
        assert.equal(result.exit, expected, `${name}\n${errors.slice(-3000)}\n${result.stderr}`);
        return { ...result, transcript, diagnostics: diagnostics(transcript), trace: await readTrace(result.stderr) };
    };
    await invoke("compiler", [compiler, "--build-info"]);
    const save = (name: string, value: unknown) => writeFileSync(join(output, name + ".json"), JSON.stringify(value, null, 2) + "\n");
    const buildInfo = (root: string) => [join(root, "package.toml"), "--target", "app", "--diagnostic-format=json"];
    const nativeFlags = ["--profile", "iteration", "--runtime-checks", "on", "--float-mode", "strict", "--linker", "system",
        "--runtime-root", repositoryRoot, "--timings", "--explain"];
    const build = (name: string, root: string, cache: string, image: string) => invoke(name,
        [compiler, "build", ...buildInfo(root), ...nativeFlags, "--cache-dir", cache, "-o", image], 0, env, root);

    const privateTypes = join(work, "private-types");
    newDirectory(privateTypes);
    writeFileSync(join(privateTypes, "package.toml"), manifest("private-types"));
    for (const [name, field, result] of [["left", "i32", 1], ["right", "i64", 2]]) {
        writeFileSync(join(privateTypes, `${name}.zeo`), `private struct Token { value: ${field} }
private async fn worker() -> i32 { return ${result}; }
private fn action(value: i32) -> i32 { return value + ${result}; }
private interface Read { fn read(value: &Self) -> i32; }
pub fn ${name}() -> i32 {
    return pick::<Token>() + pick::<[Token; 2]>() + tag::<Task<worker>>()
        + tag::<Closure<action, 1>>() + tag::<View<Read>>() + tag::<OwnedView<Read>>();
}
`);
    }
    writeFileSync(join(privateTypes, "main.zeo"), `use intrinsic;
pub fn pick<T>() -> i32 { return intrinsic.num.assert_exact(i32, intrinsic.mem.size_of(T)); }
pub fn tag<T>() -> i32 { return 7; }
fn main() -> i32 { return left() + right(); }
`);
    const privateImage = join(work, "private-types-app" + suffix);
    const privateCache = join(work, "private-cache");
    const privateCold = await build("private-types-cold", privateTypes, privateCache, privateImage);
    await invoke("private-types-run", [privateImage], 92);
    const { census: privateCensus } = readSnapshot(privateCache);
    assertOwners(privateCensus);
    assert.equal(privateCensus.instances.length, 12);
    assert.equal(new Set(privateCensus.instances.map(item => item.label)).size, 12);
    const privateWarm = await build("private-types-warm", privateTypes, privateCache, privateImage);
    assert.deepEqual(privateWarm.diagnostics, privateCold.diagnostics);
    assert.equal(privateWarm.trace?.object_hits, privateCold.trace?.object_misses);
    assert.equal(privateWarm.trace?.object_misses, 0);
    assert.equal(privateWarm.trace?.link_hits, 1);
    await invoke("private-types-warm-run", [privateImage], 92);

    const checkOptions = [compiler, "check", ...buildInfo(work), "--explain"];
    const pairedCheck = async (name: string, exit = 0) => {
        const run = async (label: string, options: string[]) => {
            const result = await invoke(label, [...checkOptions, ...options], exit);
            const trace = result.trace;
            assert.ok(trace && trace.success === (exit === 0), label);
            assert.equal(trace.generated_files + trace.object_misses + trace.object_hits + trace.link_misses + trace.link_hits, 0, label);
            for (const phase of ["lower", "emit_c", "toolchain", "preprocess", "compile_c", "link", "publish"]) {
                assert.equal(trace.phases[phase]?.calls ?? 0, 0, `${label} ${phase}`);
            }
            const stats: CheckStats[] = result.transcript.split(/\r?\n/).filter(line => line.startsWith('{"kind":"zeo.check.cache.v1",'))
                .map(line => JSON.parse(line));
            assert.ok(stats.length, `${label} check cache stats`);
            return { seconds: result.wall_seconds, diagnostics: result.diagnostics, stats };
        };
        const cached = await run(`${name}-check`, ["--cache-dir", join(work, "check-cache")]);
        const clean = await run(`${name}-clean-check`, ["--no-cache"]);
        assert.deepEqual(cached.diagnostics, clean.diagnostics, name);
        assert.ok(clean.stats.every(item => item.prior === "disabled" && item.eligible_hits === 0), name);
        if (checkIdentitySupported) assert.ok(cached.stats.every(item => item.prior !== "unavailable"), name);
        else assert.ok(cached.stats.every(item => item.prior === "unavailable" && item.eligible_hits === 0), name);
        return { cached, clean };
    };

    for (const [name, contents] of Object.entries({ "package.toml": manifest("specializations"), "generic.zeo": generic,
        "left.zeo": left, "right.zeo": right, "unrelated.zeo": unrelated,
        "main.zeo": "fn main() -> i32 { return left() + right() + extra() + steady(); }\n" })) {
        writeFileSync(join(work, name), contents);
    }
    const retained = join(work, "retained");
    const image = join(work, "fixture" + suffix);
    const result = (process.arch === "arm64" ? 7 : 5) + 64;
    const phases = [
        { name: "cold", exit: result, misses: 12, affected: /^/ },
        { name: "warm", exit: result, misses: 0 },
        { name: "private-edit", exit: result + 1, misses: 1 },
        { name: "generic-edit", exit: result + 6, misses: 3, affected: /^score::<.*, i32=3>$/ },
        { name: "layout-edit", exit: result + 2, misses: 2, affected: /^score::<.*::Wide, i32=3>$/ },
    ];
    const samples = [];
    let previous: Census | undefined;
    const genericEdit = generic.replace("size + Bonus + 1", "size + Bonus + 2");
    const layoutEdit = genericEdit.replace("Wide { value: i64 }", "Wide { value: i32 }");
    let warmHits = 0;
    for (const phase of phases) {
        console.error(`Specialization regression ${phase.name}`);
        if (phase.name === "private-edit") writeFileSync(join(work, "unrelated.zeo"), unrelated.replace("return 2;", "return 3;"));
        if (phase.name === "generic-edit") writeFileSync(join(work, "generic.zeo"), genericEdit);
        if (phase.name === "layout-edit") writeFileSync(join(work, "generic.zeo"), layoutEdit);
        const { cached, clean: cleanCheck } = await pairedCheck(phase.name);
        const hits = cached.stats.reduce((sum, item) => sum + item.eligible_hits, 0);
        if (phase.name === "cold") assert.equal(hits, 0, phase.name);
        if (phase.name === "warm" && checkIdentitySupported) {
            assert.ok(hits > 0 && cached.stats.every(item => item.prior === "loaded"));
            warmHits = hits;
        }
        if (phase.name === "private-edit" && checkIdentitySupported) {
            assert.ok(hits > 0 && hits < warmHits && cached.stats.some(item => item.eligible_checks > 0));
        }
        if (phase.name === "generic-edit" || phase.name === "layout-edit") {
            assert.equal(hits, 0, phase.name);
            if (checkIdentitySupported) assert.ok(cached.stats.every(item => item.prior === "incompatible" && item.eligible_checks > 0), phase.name);
        }
        const warm = await build(`${phase.name}-build`, work, retained, image);
        assert.ok(warm.trace);
        assert.equal(warm.trace.object_misses, phase.misses);
        assert.equal(warm.trace.phases.compile_c.calls, phase.misses);
        assert.equal(warm.trace.object_hits, 12 - phase.misses);
        assert.equal(warm.trace.frontend_cache_hits, phase.name === "warm" ? 1 : 0);
        assert.equal(warm.trace.link_hits, phase.name === "warm" ? 1 : 0);
        const specializationHits = Array.from(warm.transcript.matchAll(/^specialization (.*): reused;\r?$/gm), match => match[1]);
        const compiledSpecializations = Array.from(warm.transcript.matchAll(/^specialization (.*): compiled;/gm), match => match[1]);
        await invoke(`${phase.name}-run`, [image], phase.exit);
        const cleanCache = join(work, `${phase.name}-clean-cache`);
        const cleanImage = join(work, `${phase.name}-clean` + suffix);
        const clean = await build(`${phase.name}-clean-build`, work, cleanCache, cleanImage);
        assert.deepEqual(warm.diagnostics, clean.diagnostics);
        assert.equal(clean.trace?.object_hits, 0);
        assert.equal(clean.trace?.phases.compile_c.calls, 12);
        await invoke(`${phase.name}-clean-run`, [cleanImage], phase.exit);
        const { census, index } = readSnapshot(cleanCache);
        checkIdentities(census);
        assert.deepEqual(specializationCensus(retained, join(retained, "codegen", basename(index))), census);
        const changed = previous ? Object.keys(census.unitDigests).filter(unit => previous?.unitDigests[unit] !== census.unitDigests[unit]) : [];
        if (previous) assert.deepEqual(census.instances, previous.instances);
        const affected = census.instances.filter(item => phase.affected?.test(item.label));
        assert.deepEqual(compiledSpecializations.sort(), affected.map(item => item.label).sort(), phase.name);
        assert.deepEqual(specializationHits.sort(), census.instances.filter(item => !affected.includes(item)).map(item => item.label).sort(), phase.name);
        if (phase.name === "warm") assert.deepEqual(changed, []);
        if (phase.name === "private-edit") {
            assert.equal(changed.length, 1);
            assert.ok(!changed[0].startsWith("zeo_spec_"));
            assert.match(warm.transcript, /^object .*\/unrelated\.zeo: compiled;/m);
        }
        if (phase.name === "generic-edit" || phase.name === "layout-edit") {
            const owners = affected.map(item => Object.keys(item.units).find(unit => item.units[unit].external));
            assert.deepEqual(changed.filter(unit => unit.startsWith("zeo_spec_")).sort(), owners.sort());
            assert.equal(changed.length, phase.misses);
            if (phase.name === "layout-edit") assert.match(warm.transcript, /^object .*\/right\.zeo: compiled;/m);
        }
        save(phase.name, census);
        samples.push({ phase: phase.name, checkSeconds: cached.seconds, cleanCheckSeconds: cleanCheck.seconds, checkCache: cached.stats,
            buildSeconds: warm.wall_seconds, cleanBuildSeconds: clean.wall_seconds, changedUnits: changed,
            specializationHits, compiledSpecializations, trace: warm.trace, cleanTrace: clean.trace });
        previous = census;
    }
    const layoutWarm = await pairedCheck("layout-warm");
    assert.equal(layoutWarm.cached.stats.reduce((sum, item) => sum + item.eligible_hits, 0), warmHits);
    const rejected = [];

    for (const [name, edit, code, message] of [
        ["value-type", right.replace("comptime 6", "comptime true"), "E0001", /comptime argument must be a literal/],
        ["ownership", right.replace("const answer = returned.value;", "const answer = owned.value;"), "E0302", /moved/],
        ["nominal-type", right.replace("score::<Small, comptime 6>(&small)", "score::<Twin, comptime 6>(&small)"), "E0301", /expected .*Twin.*Small/],
    ] as const) {
        writeFileSync(join(work, "right.zeo"), edit);
        const { cached } = await pairedCheck(name, 1);
        if (checkIdentitySupported) assert.ok(cached.stats.some(item => item.prior === "loaded"), `${name} did not load the primed cache`);
        assert.ok(cached.diagnostics.some(issue => issue.code === code && message.test(issue.message)), JSON.stringify(cached.diagnostics));
        rejected.push({ name, checkCache: cached.stats });
    }
    writeFileSync(join(work, "right.zeo"), right);
    save("samples", { compilerDigest: digest(compiler), samples, layoutWarmCheck: layoutWarm.cached.stats, rejected });

    const targets = [["x86_64-linux", 5], ["aarch64-linux", 7]] as const;
    const targetCache = join(work, "target-cache");
    const exportC = async (name: string, target: string, expectHit: number, cache: string) => {
        const [source, ...options] = buildInfo(work);
        const directory = join(work, name);
        const emitted = await invoke(name, [compiler, "emit-c", source, "-o", directory, ...options,
            "--native-target", target, "--cache-dir", cache], 0, env, repositoryRoot);
        assert.equal(emitted.trace?.phases.compile_c.calls, 0);
        assert.equal(emitted.trace?.frontend_cache_hits, expectHit);
        if (expectHit) assert.equal(emitted.trace?.generated_files, 0);
        return directory;
    };
    const coldExports = new Map<string, string>();
    for (const [target] of targets) coldExports.set(target, await exportC(`${target}-cold`, target, 0, targetCache));
    function outputDigests(directory: string) {
        return readdirSync(directory).filter(name => name.endsWith(".c") || name === ".spec-units")
            .sort().map(name => [name, digest(join(directory, name))]);
    }
    for (const [target, marker] of targets) {
        const c = coldExports.get(target)!;
        const warm = await exportC(`${target}-warm`, target, 1, targetCache);
        const clean = await exportC(`${target}-clean`, target, 0, join(work, `${target}-clean-cache`));
        assert.deepEqual(outputDigests(c), outputDigests(clean), target);
        assert.deepEqual(outputDigests(warm), outputDigests(clean), target);
        const table = readFileSync(join(c, ".spec-units"), "utf8").split(/\r?\n/);
        const marked = table.find(line => line.split("\t")[1]?.startsWith("target_mark::<"));
        assert.ok(marked, `missing target_mark instance for ${target}`);
        const body = readFileSync(join(c, marked.split("\t")[0]), "utf8");
        const returned = body.match(/\breturn (zv\d+);/);
        assert.ok(returned, `missing target_mark return for ${target}`);
        assert.match(body, new RegExp(`\\b${returned[1]} = UINT64_C\\(${marker}\\);`));
    }

    if (args.flags.has("application")) {
        const root = join(work, "containers");
        newDirectory(root);
        const src = join(root, "src");
        generate("containers", src, 2, 4);
        for (const name of ["native.c", "manual.c", "manual.h"]) copyFileSync(join(benchmarkRoot, "fixtures", "runtime", name), join(src, name));
        writeFileSync(join(root, "package.toml"), manifest("containers", "src",
            '[c]\nsources = ["src/native.c", "src/manual.c", "src/baseline.c"]\ninclude-dirs = ["src"]'));
        const appCache = join(work, "app-cache");
        const app = join(work, "app" + suffix);
        const check = await invoke("application-check", [compiler, "check", ...buildInfo(root)], 0, env, root);
        const cold = await build("application-cold", root, appCache, app);
        const warm = await build("application-warm", root, appCache, app);
        assert.equal(warm.trace?.object_hits, cold.trace?.object_misses);
        assert.equal(warm.trace?.object_misses, 0);
        assert.equal(warm.trace?.link_hits, 1);
        for (const variant of [0, 1]) {
            // For seeds 4 through 7 and two modules, the two sums per round
            // are 2 * (seed + seed % 2) + 1.
            await invoke(`application-run-${variant}`, [app], 42, { ...env, ZEO_BENCH_SEED: "4", ZEO_BENCH_ROUNDS: "4",
                ZEO_BENCH_VARIANT: String(variant), ZEO_BENCH_EXPECTED: "52" }, root);
        }
        const { census } = readSnapshot(appCache);
        assertOwners(census);
        assert.equal(census.summary.genericInstances, 6);
        assert.equal(census.summary.definitions, 4);
        assert.equal(census.summary.generatedEntries, 8);
        const actual = census.instances.map(item => item.label.replace(/containers@editable:[0-9a-f]{64}:/, "")).sort();
        const expected = [0, 1].flatMap(part => [
            `generic::<part${part}::First>`, `generic::<part${part}::Second>`, `replace::<part${part}::Packet>`,
            "get0", "get1", "get2", "get3",
        ]).sort();
        assert.deepEqual(actual, expected);
        save("application", { checkSeconds: check.wall_seconds, coldSeconds: cold.wall_seconds, warmSeconds: warm.wall_seconds,
            cold: cold.trace, warm: warm.trace, census });
    }
    return 0;
});
