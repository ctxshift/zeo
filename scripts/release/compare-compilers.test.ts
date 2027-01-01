import assert from "node:assert/strict";
import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { peakKiB } from "../../benchmarks/src/shared/process_memory.ts";
import { checkWarmObjects, measureBuilds } from "./compare-compilers.ts";
import { readJson, sha } from "./evidence.ts";
import { scratch, write } from "./test-fixtures.ts";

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
