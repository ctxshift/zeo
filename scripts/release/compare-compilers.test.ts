import assert from "node:assert/strict";
import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { peakKiB } from "../../benchmarks/src/shared/process_memory.ts";
import { checkWarmObjects, measureBuilds, retainCompiler, retainEmittedC } from "./compare-compilers.ts";
import { inventory } from "./corpus.ts";
import { readJson, sha } from "./evidence.ts";
import { scratch, write } from "./test-fixtures.ts";

test("retain the original compiler image and reject a changed producer", t => {
    const root = scratch(t);
    const source = join(root, "producer");
    const destination = join(root, "compiler");
    write(source, "reference");
    const digest = sha(source);
    retainCompiler(source, destination, digest);
    write(source, "replacement");
    assert.throws(() => retainCompiler(source, destination, digest), /Compiler changed/);
    assert.equal(sha(destination), digest);
});

test("retain only emitted C matching the captured inventory", t => {
    const root = scratch(t);
    const source = join(root, "outputs", "valid-emit");
    const receipt = join(root, "corpus", "valid-emit");
    const file = join(source, "unit.c", "main.c");
    write(file, "int main(void) { return 0; }");
    write(join(source, "unit.c", ".spec-units"), "specializations");
    const expected = inventory(source);
    write(join(receipt, "files.json"), JSON.stringify(expected));
    const retain = () => retainEmittedC(root, root, "valid-emit", 0);
    retain();
    write(file, "int main(void) { return 1; }");
    assert.throws(retain, /differs from recorded inventory/);
    assert.deepEqual(inventory(join(receipt, "emitted")), expected);
});

test("a rejected C emission must leave no output", t => {
    const root = scratch(t);
    const step = "invalid-emit-c";
    const receipt = join(root, "corpus", step, "files.json");
    write(receipt, "{}");
    retainEmittedC(root, root, step, 1);
    assert.throws(() => retainEmittedC(root, root, step, 0));
    assert.throws(() => retainEmittedC(root, root, step, null));
    const source = join(root, "outputs", step);
    write(join(source, "unexpected.c"), "partial");
    assert.throws(() => retainEmittedC(root, root, step, 1));
    write(receipt, JSON.stringify(inventory(source)));
    assert.throws(() => retainEmittedC(root, root, step, 1));
});

test("warm qualification distinguishes generated C hits from object hits", () => {
    const timing = (reused: number, compiled?: number) => JSON.stringify({
        kind: "zeo.timings.v1", success: true,
        counts: { c_units: 2, c_units_reused: 2, objects_reused: reused, objects_compiled: compiled },
    });
    checkWarmObjects(timing(2) + "\n  2049 maximum resident set size\n");
    assert.throws(() => checkWarmObjects(timing(0, 2)), /generated objects/);
    assert.throws(() => checkWarmObjects(timing(1)), /generated objects/);
    assert.throws(() => checkWarmObjects(timing(2, 1)), /generated objects/);
    assert.throws(() => checkWarmObjects(""), /timings/);
});

test("native comparison reports peak memory in KiB", () => {
    assert.equal(peakKiB("  2049  maximum resident set size\n  40 page faults", "darwin"), 3);
    assert.equal(peakKiB("ZEO_PEAK_KIB=23\r\n", "win32"), 23);
    assert.equal(peakKiB("ZEO_PEAK_KIB=29\n", "linux"), 29);
    assert.throws(() => peakKiB("no measurement"), /not reported/);
});

test("native comparison starts clean and keeps the same cache and image for warm", async t => {
    const root = scratch(t);
    const dir = join(root, "build outputs");
    const evidence = join(root, "records");
    mkdirSync(evidence);
    write(join(root, "build"), `
        const fs = require("node:fs");
        const arg = key => process.argv[process.argv.indexOf(key) + 1];
        const cache = arg("--cache-dir");
        const image = arg("-o");
        if (fs.existsSync(cache)) fs.appendFileSync(image, "warm");
        else { fs.mkdirSync(cache); fs.writeFileSync(image, "clean"); }
    `);
    const run = () => measureBuilds(process.execPath, dir, root, root, "fixture", evidence, () => "fixture");
    await run();
    const clean = readJson(join(evidence, "clean.json"));
    const warm = readJson(join(evidence, "warm.json"));
    assert.deepEqual(clean.argv, warm.argv);
    assert.equal(clean.bytes, 5);
    assert.equal(warm.bytes, 9);
    assert.equal(warm.compiler_sha256, sha(process.execPath));
    await assert.rejects(run(), /EEXIST/);
    await assert.rejects(measureBuilds(process.execPath, join(root, "other"), root, root,
        "fixture", evidence, () => "changed"), /Inputs changed before clean/);
});
