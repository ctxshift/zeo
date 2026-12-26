import assert from "node:assert/strict";
import { cpSync } from "node:fs";
import { join, resolve } from "node:path";
import { generate } from "../../fixtures/generators/generate.ts";
import type { Workload } from "../../fixtures/generators/generate.ts";
import { workloads } from "../../src/build/corpus.ts";
import { applyEdits } from "../../src/build/run.ts";
import { cli, command, runCli } from "../../src/shared/harness.ts";
import { scratch } from "../../src/shared/specialty.ts";

await runCli(import.meta.main, async () => {
    const args = cli("tests/compiler/workloads.ts --compiler PATH", { compiler: { type: "string" } });
    if (!args) return 0;
    const compiler = resolve(args.required("compiler"));
    await scratch("test-benchmark-workloads-", async directory => {
        for (const name of Object.keys(workloads) as Workload[]) {
            const source = join(directory, name);
            const spec = generate(name, source, 2, 4);
            for (const scenario of ["cold", ...Object.keys(spec.edits)]) {
                const trial = join(directory, `${name}-${scenario}`);
                cpSync(source, trial, { recursive: true });
                applyEdits(trial, spec.baseline_edits?.[scenario] ?? []);
                applyEdits(trial, spec.edits[scenario] ?? []);
                const check = await command([compiler, "check", trial], 30);
                assert.equal(check.launch_error, undefined, check.stderr);
                assert.equal(check.timeout, undefined, `${name}/${scenario} timed out`);
                const expected = spec.expected_errors?.[scenario];
                if (expected) {
                    assert.equal(check.exit, 1, `${name}/${scenario}`);
                    assert.ok(check.stderr.includes(expected), check.stderr);
                } else {
                    assert.equal(check.exit, 0, `${name}/${scenario}\n${check.stderr}`);
                }
                console.log(`${name}/${scenario}: ${expected ? "rejected as expected" : "accepted"}`);
            }
        }
    });
    return 0;
});
