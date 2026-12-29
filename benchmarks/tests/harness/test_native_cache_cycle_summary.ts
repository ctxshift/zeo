import assert from "node:assert/strict";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import { summarizeNativeCacheCycle } from "../../src/build/native_cache_cycle_summary.ts";

test("MSVC cache cycle keeps native-only and generated transcript bytes distinct", t => {
    const root = mkdtempSync(join(tmpdir(), "zeo-native-cache-summary-"));
    t.after(() => rmSync(root, { recursive: true, force: true }));
    t.mock.method(console, "table", () => {});
    const receipt = join(root, "receipt.json");
    const summary = join(root, "summary.json");
    const records = [];
    for (const scenario of ["clean", "warm", "private-edit", "zeo-function-body-edit"]) {
        for (const side of ["base", "new"]) {
            const native = [1, 10];
            const generated = [2, 40];
            const generatedReuse = side === "new" && (scenario === "warm" || scenario === "private-edit");
            const byteSamples = generatedReuse ? [native] : [native, generated, [2, 50]];
            const measurement = {
                side, scenario, seconds: 0.1, preprocess: { child_samples: byteSamples.length, wall_ns: 10_000_000 },
                validation: { wall_ns: 2_000_000 }, compile: { child_samples: scenario === "warm" ? 0 : 1 },
                link: { child_samples: scenario === "warm" ? 0 : 1 }, executable_exit: 42,
            };
            records.push({ ...measurement, repetition: 1 });
            records.push({ ...measurement, repetition: "bytes", byte_samples: byteSamples,
                bytes: byteSamples.reduce((total, row) => total + row[1], 0),
                pass_units: byteSamples.reduce((total, row) => total + row[0], 0) });
        }
    }
    writeFileSync(receipt, JSON.stringify({ samples: 1, records }));
    summarizeNativeCacheCycle(receipt);
    const rows = JSON.parse(readFileSync(summary, "utf8"));
    assert.equal(rows.length, 8);
    const warm = rows.find(row => row.scenario === "warm" && row.compiler === "new");
    assert.deepEqual([warm.preprocess_processes, warm.unit_passes, warm.transcript_bytes, warm.generated_first_pass_bytes], [1, 1, 10, 0]);
    const privateEdit = rows.find(row => row.scenario === "private-edit" && row.compiler === "new");
    assert.equal(privateEdit.generated_first_pass_bytes, 0);
    const clean = rows.find(row => row.scenario === "clean" && row.compiler === "base");
    assert.deepEqual([clean.preprocess_processes, clean.unit_passes, clean.transcript_bytes, clean.generated_first_pass_bytes], [3, 5, 100, 40]);

    const timed = records.find(row => row.scenario === "warm" && row.side === "new" && row.repetition === 1);
    assert.ok(timed);
    timed.preprocess = { ...timed.preprocess, child_samples: 2 };
    writeFileSync(receipt, JSON.stringify({ samples: 1, records }));
    assert.throws(() => summarizeNativeCacheCycle(receipt), { code: "ERR_ASSERTION" });
});
