import assert from "node:assert/strict";
import { existsSync, readFileSync, statSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { writeMatchPackage } from "../../fixtures/generators/incremental_match.ts";
import { capture, readTrace, traceEnvironment } from "../../src/build/build_trace.ts";
import { cli, digest, files, integer, median, newDirectory, runCli, sha256, UsageError } from "../../src/shared/harness.ts";
import { repositoryRoot } from "../../src/shared/paths.ts";

type CacheStats = {
    kind: "zeo.check.cache.v1";
    mode: "production" | "tests";
    prior: "disabled" | "unavailable" | "missing" | "loaded" | "corrupt" | "incompatible";
    eligible: number;
    ineligible: number;
    eligible_hits: number;
    eligible_checks: number;
    stateful: number;
    resolver_ns: number;
    checker_ns: number;
};

type DiagnosticBatch = {
    diagnostics: {
        code: string;
        severity: string;
        primary: { path: string; line: number; byte_start: number; byte_end: number } | null;
    }[];
};

const appManifest = `manifest-version = 1
[package]
name = "incremental-check-app"
version = "0.1.0"
source-root = "src"
[targets.fixture]
kind = "executable"
root-module = ""
`;

const appMain = `private fn adjustment(value: i32) -> i32 { return value + 42; }
fn main() -> i32 {
    const reading: i32 = 2;
    return adjustment(reading) + clamp(4) + experimental(reading) + owned_value();
}
`;

const semanticInputs = `use intrinsic;
const FALLBACK: i32 = 7;

fn clamp(value: i32) -> i32 {
    if value < 0 { return 0; }
    return value;
}
fn spare(value: i32) -> i32 { return value * 2; }
fn ambient() -> i32 { return FALLBACK; }
fn generic<T>(value: &T) -> i32 { _ = value; return 10; }
fn fold_input() -> i32 { return 13; }
fn folded() -> i32 { return fold_input(); }
fn experimental(value: i32) -> i32 {
    return generic::<i32>(&value) + intrinsic.comptime.eval(folded());
}
`;

const ownership = `use intrinsic;
resource struct Item { value: i32 }
fn owned_value() -> i32 {
    const item = Item { value: 1 };
    unsafe { intrinsic.ownership.assume_released(move item); }
    return 1;
}
`;

const passingTest = 'test "paired test sees its module" { const value: i32 = clamp(1); _ = value; }\n';
const failingTest = 'test "paired test sees its module" { const value: i32 = true; _ = value; }\n';

function fixture(root: string, kind: "app" | "compiler-derived") {
    newDirectory(root);
    const manifest = join(root, "package.toml");
    const source = join(root, "src");
    newDirectory(source);
    const main = join(source, "main.zeo");
    if (kind === "compiler-derived") {
        writeMatchPackage(source);
        writeFileSync(manifest, readFileSync(join(source, "package.toml"), "utf8").replace('source-root = "."', 'source-root = "src"'));
        const lexer = readFileSync(join(repositoryRoot, "compiler/src/lexer/scanner.zeo"), "utf8");
        const whitespace = lexer.match(/^fn whitespace\(byte: u8\) -> bool \{[\s\S]*?^}/m)?.[0];
        assert.ok(whitespace, "compiler lexer fixture has a whitespace predicate");
        writeFileSync(join(source, "lexer.zeo"), whitespace + "\n");
        writeFileSync(join(source, "alternate_enum.zeo"), "enum Other { V47 }\n");
        const entry = readFileSync(main, "utf8");
        rewrite(main, entry, "return adjustment(0) + observed(0);",
            "return adjustment(0) + observed(0) + experimental(2);");
    } else {
        writeFileSync(manifest, appManifest);
        writeFileSync(join(source, "main.zeo"), appMain);
        writeFileSync(join(source, "ownership.zeo"), ownership);
    }
    const semantics = join(source, "semantics.zeo");
    const tests = join(source, "semantics_test.zeo");
    writeFileSync(semantics, semanticInputs);
    writeFileSync(tests, passingTest);
    return { manifest, main, semantics, tests, original: readFileSync(main, "utf8") };
}

function rewrite(path: string, original: string, before: string, after: string) {
    assert.ok(original.includes(before), before);
    writeFileSync(path, original.replace(before, after));
}

function diagnosticRecords(text: string): DiagnosticBatch[] {
    return text.split(/\r?\n/).filter(Boolean)
        .map(line => JSON.parse(line))
        .filter(value => value.kind !== "zeo.build.trace.v1") as DiagnosticBatch[];
}

function checkSlots(cache: string) {
    const entries = files(cache).filter(path => !path.replaceAll("\\", "/").includes("/check-test-facts-v1/"));
    assert.ok(entries.length <= 32);
    for (const path of entries) {
        assert.match(path.replaceAll("\\", "/"), /\/check-definitions-v1\/(production|tests)-[0-9a-f]\.cache$/);
        assert.ok(statSync(path).size <= (32_768 + 3) * 65 + 128);
    }
    return entries;
}

async function exercise(
    compiler: string, work: string, output: string, timeout: number, kind: "app" | "compiler-derived", cleanFirst: boolean,
) {
    const project = fixture(work, kind);
    const cache = join(work, "cache");
    const args = [project.manifest, "--target", "fixture", "--diagnostic-format=json"];
    const env = { ...traceEnvironment(true, false, false), CC: join(work, "unavailable-cc") };
    const evidence: Record<string, { seconds: number; firstDiagnosticSeconds?: number; stats: CacheStats[] }> = {};
    const invoke = async (label: string, command: string[], expected: number) => {
        const logs = join(output, label);
        newDirectory(logs);
        const result = await capture([compiler, ...command], logs, timeout, env, work,
            expected === 0 ? undefined : line => line.startsWith('{"diagnostics":[{'));
        const stderr = readFileSync(result.stderr, "utf8");
        assert.equal(result.timedOut, false, result.stderr);
        assert.equal(result.launchError, undefined, result.stderr);
        assert.equal(result.exit, expected, stderr);
        if (expected !== 0) assert.ok(result.first_diagnostic_seconds !== undefined &&
            result.first_diagnostic_seconds <= result.wall_seconds, result.stderr);
        return { result, stderr, stdout: readFileSync(result.stdout, "utf8") };
    };
    const check = async (label: string, options: string[], expected = 0) => {
        const { result, stderr, stdout } = await invoke(label, ["check", ...args, ...options], expected);
        const trace = await readTrace(result.stderr);
        assert.ok(trace && trace.success === (expected === 0), label);
        assert.equal(trace.generated_files, 0, label);
        assert.equal(trace.object_misses + trace.object_hits + trace.link_misses + trace.link_hits, 0, label);
        for (const phase of ["lower", "emit_c", "toolchain", "preprocess", "compile_c", "link", "publish"]) {
            assert.equal(trace.phases[phase]?.calls ?? 0, 0, `${label} ${phase}`);
        }
        const stats = stdout.split(/\r?\n/).filter(Boolean).map(line => JSON.parse(line) as CacheStats);
        assert.ok(stats.every(record => record.kind === "zeo.check.cache.v1"), stdout);
        assert.ok(stats.every(record => record.resolver_ns > 0 && record.checker_ns > 0), stdout);
        assert.equal(trace.phases.check_definition?.calls ?? 0, stats.reduce((sum, item) => sum + item.eligible_checks, 0), label);
        if (stats.every(record => record.prior === "disabled")) {
            for (const phase of ["check_compiler_identity", "definition_cache_load", "definition_cache_validate"]) {
                assert.equal(trace.phases[phase]?.calls ?? 0, 0, `${label} ${phase}`);
            }
        }
        evidence[label] = { seconds: result.wall_seconds, firstDiagnosticSeconds: result.first_diagnostic_seconds, stats };
        writeFileSync(join(output, "samples.json"), JSON.stringify(evidence, null, 2) + "\n");
        console.error(`${kind} ${label} ${result.wall_seconds.toFixed(3)}s`);
        return { stats, diagnostics: diagnosticRecords(stderr) };
    };
    const cached = ["--cache-dir", cache, "--explain"];
    const paired = async (label: string, expected = 0) => {
        const cleanCheck = () => check(label + "-clean", ["--no-cache", "--explain"], expected);
        const cleanBefore = cleanFirst ? await cleanCheck() : undefined;
        const actual = await check(label, cached, expected);
        const oracle = cleanBefore ?? await cleanCheck();
        assert.deepEqual(actual.diagnostics, oracle.diagnostics, label);
        assert.ok(actual.stats.length > 0, label);
        assert.ok(actual.stats.every(item => item.prior !== "unavailable"), "running compiler image identity is unavailable");
        assert.ok(oracle.stats.every(item => item.prior === "disabled"));
        return actual;
    };
    const anyHit = ({ stats }: { stats: CacheStats[] }) => stats.reduce((sum, item) => sum + item.eligible_hits, 0);

    const warningSource = semanticInputs.replace("return value;", "return value;  ");
    writeFileSync(project.semantics, warningSource);
    const cleanLint = await invoke("warnings-clean", ["lint", ...args], 0);
    assert.match(cleanLint.stderr, /W0001/);
    writeFileSync(project.semantics, semanticInputs);
    await check("passing-control", ["--no-cache"]);
    writeFileSync(project.tests, failingTest);
    const negative = await check("failing-control", ["--no-cache"], 1);
    assert.match(JSON.stringify(negative.diagnostics), /semantics_test\.zeo/);
    writeFileSync(project.tests, passingTest);

    const cold = await paired("cold");
    assert.equal(anyHit(cold), 0);
    const warm = await paired("unchanged");
    assert.ok(anyHit(warm) > 0);
    assert.ok(warm.stats.some(item => item.mode === "tests" && item.eligible_hits > 0));
    assert.ok(warm.stats.some(item => item.stateful > 0), "ambient constant reader stays live");
    assert.ok(!existsSync(join(work, ".zeo-cache")));
    assert.equal(checkSlots(cache).length, 2);
    for (const path of checkSlots(cache)) {
        assert.equal(readFileSync(path, "utf8").split("\n")[2], digest(compiler), "cache pins the actual image bytes");
    }

    if (kind === "app") {
        writeFileSync(project.main, project.original + "\nfn extra_rule() -> i32 { return 7; }\n");
        const added = await paired("function-added");
        assert.equal(anyHit(added), 0);
        assert.deepEqual(added.stats.map(item => item.prior), ["incompatible", "incompatible"]);
        writeFileSync(project.main, project.original);
        const removed = await paired("function-removed");
        assert.equal(anyHit(removed), 0);
        assert.deepEqual(removed.stats.map(item => item.prior), ["incompatible", "incompatible"]);
    }

    rewrite(project.main, project.original, "value + 42", "value + 43");
    const body = await paired("body");
    assert.ok(anyHit(body) > 0 && anyHit(body) < anyHit(warm));
    assert.ok(body.stats.some(item => item.eligible_checks > 0));

    const bodyEdit = readFileSync(project.main, "utf8");
    rewrite(project.main, bodyEdit, "return value + 43;", "return true;");
    const bodyError = await paired("body-type-error", 1);
    assert.ok(anyHit(bodyError) > 0);
    const bodyMismatch = bodyError.diagnostics[0]?.diagnostics[0];
    assert.equal(bodyMismatch?.code, "E0301");
    assert.equal(bodyMismatch?.primary?.line, 1);
    writeFileSync(project.main, bodyEdit);
    assert.ok(anyHit(await paired("body-type-recovery")) > 0);

    rewrite(project.main, bodyEdit, "adjustment(value: i32) -> i32 { return value + 43; }",
        "adjustment(value: bool) -> i32 { if value { return 43; } return 0; }");
    const signature = await paired("signature", 1);
    assert.equal(anyHit(signature), 0);
    const caller = bodyEdit.split(/\r?\n/).findIndex(line => line.includes("return adjustment(")) + 1;
    const mismatch = signature.diagnostics[0]?.diagnostics[0];
    assert.equal(mismatch?.code, "E0301");
    assert.equal(mismatch?.primary?.line, caller, "the unchanged caller must be rechecked");
    assert.match(mismatch?.primary?.path ?? "", /main\.zeo$/);
    writeFileSync(project.main, bodyEdit);

    rewrite(project.semantics, semanticInputs, "return 10;", "return 11;");
    const generic = await paired("generic");
    assert.equal(anyHit(generic), 0);
    assert.ok(generic.stats.some(item => item.prior === "incompatible"));
    const genericEdit = readFileSync(project.semantics, "utf8");
    rewrite(project.semantics, genericEdit, "return 13;", "return 14;");
    const comptime = await paired("comptime");
    assert.ok(anyHit(comptime) > 0);
    assert.ok(comptime.stats.some(item => item.eligible_checks > 0));
    const comptimeEdit = readFileSync(project.semantics, "utf8");
    rewrite(project.semantics, comptimeEdit, "return 14;", "return 1 / 0;");
    const evaluationError = await paired("comptime-dependency-error", 1);
    assert.ok(anyHit(evaluationError) > 0);
    assert.match(JSON.stringify(evaluationError.diagnostics), /division by zero/i);
    writeFileSync(project.semantics, comptimeEdit);

    writeFileSync(project.tests, "\n\n" + failingTest);
    const failure = await paired("error-introduction", 1);
    assert.ok(failure.stats.some(item => item.mode === "production" && item.eligible_hits > 0));
    const shifted = failure.diagnostics[0]?.diagnostics[0];
    assert.equal(shifted?.code, "E0301");
    assert.equal(shifted?.primary?.line, 3);
    assert.match(shifted?.primary?.path ?? "", /semantics_test\.zeo$/);
    writeFileSync(project.tests, "\n\n" + passingTest);
    assert.ok(anyHit(await paired("recovery")) > 0);

    const corrupted = checkSlots(cache).find(path => path.includes("production-"));
    assert.ok(corrupted);
    if (kind === "app") {
        const good = readFileSync(corrupted, "utf8").split("\n");
        const malformed = good.slice(1);
        malformed[2] = "0".repeat(64);
        malformed[3] = "g".repeat(64);
        const malformedPayload = malformed.join("\n");
        writeFileSync(corrupted, `zeo-definition-check-v1\t${sha256(malformedPayload)}\n${malformedPayload}`);
        const badRecord = await paired("malformed-record");
        assert.equal(badRecord.stats[0]?.prior, "corrupt");
        assert.equal(badRecord.stats[0]?.eligible_hits, 0);

        const shortPayload = good.slice(1, -2).join("\n") + "\n";
        writeFileSync(corrupted, `zeo-definition-check-v1\t${sha256(shortPayload)}\n${shortPayload}`);
        const shortRecord = await paired("missing-record");
        assert.equal(shortRecord.stats[0]?.prior, "corrupt");
        assert.equal(shortRecord.stats[0]?.eligible_hits, 0);
    }
    writeFileSync(corrupted, "zeo-definition-check-v1\t" + "0".repeat(64) + "\ntruncated\n");
    assert.equal((await paired("corrupt")).stats[0]?.prior, "corrupt");
    const contents = readFileSync(corrupted, "utf8");
    const lines = contents.split("\n");
    lines[2] = "0".repeat(64);
    const payload = lines.slice(1).join("\n");
    writeFileSync(corrupted, `zeo-definition-check-v1\t${sha256(payload)}\n${payload}`);
    assert.equal((await paired("compiler-incompatible")).stats[0]?.prior, "incompatible");
    writeFileSync(corrupted, "x".repeat((32_768 + 3) * 65 + 129));
    assert.equal((await paired("oversized")).stats[0]?.prior, "corrupt");
    assert.equal(checkSlots(cache).length, 2);

    const target = await check("changed-target", [...cached, "--single-threaded"]);
    assert.equal(anyHit(target), 0);
    assert.ok(target.stats.some(item => item.prior === "incompatible"));
    const cleanTarget = await check("changed-target-clean", ["--no-cache", "--single-threaded"]);
    assert.deepEqual(target.diagnostics, cleanTarget.diagnostics);
    await paired("target-restored");

    const defaultCold = await check("default-cold", ["--explain"]);
    assert.equal(anyHit(defaultCold), 0);
    assert.ok(defaultCold.stats.every(item => item.prior === "disabled"));
    assert.ok(!existsSync(join(work, ".zeo-cache")));

    if (kind === "app") {
        const owner = join(work, "src", "ownership.zeo");
        rewrite(owner, ownership, "return 1;", "return item.value;");
        const invalidOwnership = await paired("use-after-move", 1);
        assert.ok(anyHit(invalidOwnership) > 0);
        assert.match(JSON.stringify(invalidOwnership.diagnostics), /moved value/);
        writeFileSync(owner, ownership);

        const concurrent = ["--cache-dir", join(work, "concurrent-cache"), "--explain"];
        const compiled = await Promise.all([
            check("parallel-check-a", concurrent),
            check("parallel-check-b", concurrent),
        ]);
        assert.deepEqual(compiled[0].diagnostics, compiled[1].diagnostics);
        assert.ok(anyHit(await check("parallel-check-warm", concurrent)) > 0);
        assert.equal(checkSlots(join(work, "concurrent-cache")).length, 2);

        const graph = await invoke("inspection", ["check", ...args, ...cached, "--emit-graph=json"], 0);
        const graphClean = await invoke("inspection-clean", ["check", ...args, "--emit-graph=json", "--no-cache"], 0);
        assert.deepEqual(JSON.parse(graph.stdout), JSON.parse(graphClean.stdout));

        const manifest = readFileSync(project.manifest, "utf8");
        const targets = Array.from({ length: 17 }, (_, index) => `extra_${index}`);
        const additions = targets.map(name => `[targets.${name}]\nkind = "executable"\nroot-module = ""\n`).join("\n");
        writeFileSync(project.manifest, manifest + "\n" + additions);
        for (const name of targets) {
            await invoke(`churn-${name}`, ["check", project.manifest, "--target", name, "--cache-dir", cache], 0);
        }
        assert.ok(checkSlots(cache).length > 2, "target churn populated additional cache slots");
        writeFileSync(project.manifest, manifest);
    } else {
        const variants = join(work, "src", "a.zeo");
        const selector = join(work, "src", "block_0.zeo");
        const originalEnum = readFileSync(variants, "utf8");
        const originalSelectors = readFileSync(selector, "utf8");
        assert.ok(anyHit(warm) >= 24 * 4, "the maintained 24 by 48 fixture must reuse its selectors");
        rewrite(selector, originalSelectors, "Choice.V47 => 48,", "Choice.V47 => 49,");
        const matchBody = await paired("enum-match-body");
        assert.ok(anyHit(matchBody) >= 23 * 4 && matchBody.stats.some(item => item.eligible_checks > 0));
        writeFileSync(selector, originalSelectors);
        rewrite(variants, originalEnum, "V47 }", "V47, Extra }");
        const enumEdit = await paired("enum-variant-added", 1);
        assert.equal(anyHit(enumEdit), 0);
        assert.equal(readFileSync(selector, "utf8"), originalSelectors);
        assert.match(JSON.stringify(enumEdit.diagnostics), /non-exhaustive/i);
        rewrite(variants, originalEnum, "V47 }", "V47(i32) }");
        const payload = await paired("enum-variant-payload", 1);
        assert.equal(anyHit(payload), 0);
        assert.match(JSON.stringify(payload.diagnostics), /payload|pattern/i);
        writeFileSync(variants, originalEnum);
        rewrite(selector, originalSelectors, "Choice.V47 => 48,", "Other.V47 => 48,");
        const wrongOwner = await paired("enum-wrong-owner", 1);
        assert.ok(anyHit(wrongOwner) > 0);
        assert.match(JSON.stringify(wrongOwner.diagnostics), /expected .*Choice, found .*Other/i);
        rewrite(selector, originalSelectors, "Choice.V47 => 48,", "Choice.V47 if true => 48,\n        Choice.V47 => 49,");
        await paired("enum-guarded-arm");
        const guarded = await paired("enum-guarded-arm-warm");
        assert.ok(anyHit(guarded) > 0 && anyHit(guarded) < anyHit(warm), "guarded selector must stay live");
        writeFileSync(selector, originalSelectors);
    }
    writeFileSync(project.semantics, warningSource);
    const warmLint = await invoke("warnings-with-cache", ["lint", ...args], 0);
    assert.deepEqual(diagnosticRecords(warmLint.stderr), diagnosticRecords(cleanLint.stderr));

    return evidence;
}

async function main() {
    const config = cli("tests/compiler/incremental_check_test.ts --compiler PATH --output NEW_DIR --work NEW_DIR [--timeout SECONDS] [--samples N]", {
        compiler: { type: "string" }, output: { type: "string" }, work: { type: "string" },
        timeout: { type: "string", default: "60" }, samples: { type: "string", default: "1" },
    });
    if (!config) return 0;
    const compiler = resolve(config.required("compiler"));
    const work = resolve(config.required("work"));
    const output = resolve(config.required("output"));
    const timeout = integer(config.required("timeout"));
    const samples = integer(config.required("samples"));
    if (timeout < 1 || timeout > 2_147_483 || samples < 1) throw new UsageError("timeout and samples must be positive");
    newDirectory(work);
    newDirectory(output);
    const fixtures = ["app", "compiler-derived"] as const;
    const totals: Record<string, Record<string, number[]>> = {};
    const diagnosticTotals: Record<string, Record<string, number[]>> = {};
    for (const name of fixtures) {
        const timings: Record<string, number[]> = {};
        const diagnoses: Record<string, number[]> = {};
        for (let sample = 1; sample <= samples; sample++) {
            const directory = join(name, String(sample));
            const evidence = await exercise(compiler, join(work, directory), join(output, directory), timeout, name, sample % 2 === 0);
            for (const [edit, value] of Object.entries(evidence)) {
                (timings[edit] ??= []).push(value.seconds);
                if (value.firstDiagnosticSeconds !== undefined) {
                    (diagnoses[edit] ??= []).push(value.firstDiagnosticSeconds);
                }
            }
        }
        totals[name] = timings;
        diagnosticTotals[name] = diagnoses;
    }
    const medians = (values: typeof totals) => Object.fromEntries(Object.entries(values).map(([name, edits]) => [name,
        Object.fromEntries(Object.entries(edits).map(([edit, seconds]) => [edit, median(seconds)])),
    ]));
    writeFileSync(join(output, "summary.json"), JSON.stringify({
        compilerSha256: digest(compiler), host: `${process.platform}-${process.arch}`, samples,
        medians: medians(totals), firstDiagnosticMedians: medians(diagnosticTotals),
    }, null, 2) + "\n");
    return 0;
}

await runCli(import.meta.main, main);
