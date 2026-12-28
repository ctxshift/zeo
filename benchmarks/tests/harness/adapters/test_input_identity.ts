import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { copyFileSync, mkdirSync, mkdtempSync, realpathSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { test } from "node:test";
import type { TestContext } from "node:test";
import { freeze, verify } from "../../../src/build/corpus.ts";
import type { Frozen } from "../../../src/build/corpus.ts";
import { digest, readJson } from "../../../src/shared/harness.ts";
import { benchmarkInputs, legacyBenchmarkInputs, selfBuildSourceInputs } from "../../../src/shared/input_identity.ts";
import { benchmarkRoot, evidenceRoot } from "../../../src/shared/paths.ts";
import { inputContext } from "../../../../scripts/benchmarks/run_benchmark.ts";

function scratch(t: TestContext): string {
    const directory = mkdtempSync(join(realpathSync(tmpdir()), "zeo-benchmark-inputs-"));
    t.after(() => rmSync(directory, { recursive: true, force: true }));
    return directory;
}

function write(base: string, path: string, content = path): string {
    const file = join(base, path);
    mkdirSync(dirname(file), { recursive: true });
    writeFileSync(file, content);
    return file;
}

test("a relocated harness finds the checkout and benchmark data from outside the checkout", t => {
    const directory = scratch(t), checkout = join(directory, "checkout");
    write(checkout, ".mise.toml", "monorepo_root = true\n");
    const nested = join(checkout, "benchmarks", "src", "shared");
    mkdirSync(nested, { recursive: true });
    for (const name of ["paths.ts", "harness.ts"]) copyFileSync(join(benchmarkRoot, "src/shared", name), join(nested, name));
    const script = write(checkout, "benchmarks/src/check.ts", `
        import { root } from "./shared/harness.ts";
        import { repositoryRoot } from "./shared/paths.ts";
        console.log(JSON.stringify([repositoryRoot, root]));
    `);
    const result = spawnSync(process.execPath, [script], { cwd: directory, encoding: "utf8" });
    assert.ifError(result.error);
    assert.equal(result.status, 0, result.stderr);
    assert.deepEqual(JSON.parse(result.stdout), [checkout, join(checkout, "benchmarks")]);
});

test("inventory hashes nested sources and fixtures using sorted slash-separated paths", t => {
    const first = scratch(t), second = scratch(t);
    const paths = [
        "benchmarks/fixtures/build/fixture.json",
        "benchmarks/fixtures/build/src/nested/main.zeo",
        "benchmarks/fixtures/build/src/native/helper.cpp",
        "benchmarks/fixtures/check/spec.tsv",
        "benchmarks/src/build.ts",
        "benchmarks/src/build/run.ts",
        "benchmarks/src/shared/util.mjs",
        "benchmarks/fixtures/templates/parser.zeo",
        "scripts/benchmarks/shared/tool.ts",
    ];
    for (const path of paths.toReversed()) write(first, path);
    for (const path of paths) write(second, path);
    const baseline = benchmarkInputs(first);
    assert.deepEqual(Object.keys(baseline), paths.toSorted());
    assert.equal(JSON.stringify(baseline), JSON.stringify(benchmarkInputs(second)));
    for (const path of paths) assert.equal(baseline[path], digest(join(first, path)));

    for (const path of paths) write(first, path, "changed bytes\r\n");
    const edited = benchmarkInputs(first);
    for (const path of paths) assert.notEqual(edited[path], baseline[path], path);
    const added = "benchmarks/src/build/another.ts";
    const addedFile = write(first, added);
    assert.deepEqual(benchmarkInputs(first), { ...edited, [added]: digest(addedFile) });
    rmSync(addedFile);
    assert.deepEqual(benchmarkInputs(first), edited);
    const before = "benchmarks/src/build/run.ts", after = "benchmarks/src/build/moved.ts";
    renameSync(join(first, before), join(first, after));
    const moved = benchmarkInputs(first);
    assert.equal(Object.hasOwn(moved, before), false);
    assert.equal(moved[after], edited[before]);
    rmSync(join(first, after));
    assert.equal(Object.hasOwn(benchmarkInputs(first), after), false);
});

test("benchmark logs, documentation, history and results do not change the inventory", t => {
    const checkout = scratch(t);
    write(checkout, "benchmarks/src/run.ts");
    const baseline = benchmarkInputs(checkout);
    for (const path of [
        "benchmarks/evidence/manifests/corpus.json", "benchmarks/evidence/history.jsonl", "benchmarks/run.log", "benchmarks/README.md",
        "benchmarks/fixtures/build/README.md", "benchmarks/fixtures/build/report.json",
        "benchmarks/evidence/named-reports/run.c", "benchmarks/evidence/reports/run.ts", "benchmarks/reports/run.ts",
        "benchmarks/docs/sample.zeo",
        "benchmarks/evidence/fixtures/results.json", "scripts/benchmarks/logs/run.ts",
    ]) write(checkout, path);
    assert.deepEqual(benchmarkInputs(checkout), baseline);
});

test("self-build identity follows working compiler and runtime bytes, including untracked inputs", t => {
    const checkout = scratch(t);
    const manifest = "compiler/package.toml", lock = "compiler/package.lock";
    const source = "compiler/src/main.zeo", runtime = "src/codegen/runtime/header.h";
    for (const path of [manifest, lock, source, runtime]) write(checkout, path);
    const baseline = selfBuildSourceInputs(checkout);
    assert.deepEqual(Object.keys(baseline), [lock, manifest, source, runtime]);

    const added = "compiler/src/nested/untracked.zeo";
    const addedFile = write(checkout, added);
    assert.equal(selfBuildSourceInputs(checkout)[added], digest(addedFile));
    rmSync(addedFile);
    assert.deepEqual(selfBuildSourceInputs(checkout), baseline);

    write(checkout, source, "working-tree edit");
    write(checkout, runtime, "working-tree native edit");
    write(checkout, "target/ignored.c");
    const changed = selfBuildSourceInputs(checkout);
    assert.deepEqual(Object.keys(changed), Object.keys(baseline));
    assert.notEqual(changed[source], baseline[source]);
    assert.notEqual(changed[runtime], baseline[runtime]);
});

test("new corpus and build history use the same versioned implementation inventory", t => {
    const directory = scratch(t), generated = join(directory, "corpus");
    const compiler = write(directory, "compiler");
    const frozen = freeze(generated, compiler, {});
    const context = inputContext([]);
    assert.equal(frozen.input_schema, 2);
    assert.equal(context.input_schema, frozen.input_schema);
    assert.deepEqual(context.harness, frozen.input_sha256);
    for (const path of [
        "benchmarks/src/build/run.ts", "benchmarks/src/self-host/self_build.ts", "benchmarks/src/runtime/policy_io.ts",
        "benchmarks/src/interop/cpp_interop.ts", "benchmarks/src/wasi/wasi_command.ts", "benchmarks/src/lsp/lsp.ts",
        "benchmarks/src/verification/verify_lean.ts", "benchmarks/src/shared/paths.ts",
        "benchmarks/fixtures/generators/generate.ts", "benchmarks/fixtures/templates/parser.zeo",
        "benchmarks/fixtures/runtime/native.c", "benchmarks/fixtures/runtime/manual.h",
        "benchmarks/fixtures/build/fixture.json", "benchmarks/fixtures/build/math/answer.zeo",
        "benchmarks/fixtures/policy-io/package.toml", "benchmarks/fixtures/checked-ir/checked_ir_oracle.patch",
        "benchmarks/tests/harness/test_runner.ts", "benchmarks/tests/compiler/workloads.ts", "scripts/benchmarks/run_benchmark.ts",
    ]) assert.match(frozen.input_sha256[path], /^[0-9a-f]{64}$/, path);
    const manifest = write(directory, "manifest.json", JSON.stringify(frozen));
    const result = spawnSync(process.execPath, [join(benchmarkRoot, "src/build/corpus.ts"), "--root", generated,
        "--compiler", compiler, "--manifest", manifest, "--verify"], { cwd: directory, encoding: "utf8" });
    assert.ifError(result.error);
    assert.equal(result.status, 0, result.stderr);
    assert.throws(() => verify({ ...frozen, input_schema: 99 }, generated, compiler), /unsupported benchmark input schema/);
});

test("unversioned manifests match the legacy input rules and retain archived Python provenance", t => {
    const directory = scratch(t), generated = join(directory, "corpus");
    const compiler = write(directory, "compiler");
    const frozen: Frozen = freeze(generated, compiler, {});
    delete frozen.input_schema;
    const legacy = { ...frozen, input_sha256: legacyBenchmarkInputs() };
    assert.equal(legacy.input_sha256["run.ts"], digest(join(benchmarkRoot, "src/build/run.ts")));
    assert.equal(legacy.input_sha256["templates/parser.zeo"], digest(join(benchmarkRoot, "fixtures/templates/parser.zeo")));
    assert.equal(Object.hasOwn(legacy.input_sha256, "fixtures/build/fixture.json"), false);
    verify(legacy, generated, compiler);
    assert.throws(() => verify(frozen, generated, compiler), /benchmark implementation differs/);

    const archived = readJson<Frozen>(join(evidenceRoot, "manifests/corpus.json"));
    assert.equal(archived.input_schema, undefined);
    assert.match(archived.input_sha256["run.py"], /^[0-9a-f]{64}$/);
    assert.throws(() => verify({ ...archived, compiler_sha256: digest(compiler) }, generated, compiler),
        /benchmark implementation differs/);
});
