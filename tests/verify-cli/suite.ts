import assert from "node:assert/strict";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { workspace, type Cases } from "./support.ts";

export function selectCases(cases: Cases, requested: string[], label = "verification CLI case") {
    const names = Object.keys(cases);
    assert.ok(names.length > 0, "verification CLI inventory is empty");
    assert.equal(new Set(requested).size, requested.length, "duplicate case names");
    for (const name of requested) {
        if (!Object.hasOwn(cases, name)) throw Error(`Unknown ${label} "${name}"`);
    }
    return requested.length ? names.filter(name => requested.includes(name)) : names;
}

export async function runCases(compiler: string, cases: Cases, selected: string[], lean?: Parameters<typeof workspace>[3]) {
    assert.ok(selected.length > 0, "selection contains no runnable cases");
    const evidence = lean && join(import.meta.dirname, "../../artifacts/lean-cli");
    if (evidence) mkdirSync(evidence, { recursive: true });
    const suiteDeadline = performance.now() + (lean ? 3_600_000 : 480_000);
    const caseBudget = lean ? 720_000 : 120_000;
    const timings: { name: string; seconds: number }[] = [];
    let passed = 0;
    for (const name of selected) {
        const started = performance.now();
        if (started >= suiteDeadline) break;
        const deadline = Math.min(started + caseBudget, suiteDeadline);
        const directory = mkdtempSync(join(evidence || tmpdir(), lean ? "run-" : "zeo-verify-cli-"));
        if (lean) console.log(`Running ${name}. Evidence: ${directory}`);
        try {
            await cases[name](workspace(compiler, directory, deadline, lean));
            assert.ok(performance.now() <= deadline, "case deadline exceeded");
            passed++;
            console.log(`PASS ${name} (${Math.round(performance.now() - started)} ms)`);
        } catch (error) {
            const detail = error instanceof Error ? error.stack ?? error.message : String(error);
            if (lean) writeFileSync(join(directory, "failure.log"), detail);
            console.error(`FAIL ${name}\n${detail.slice(0, 8_000)}`);
        } finally {
            timings.push({ name, seconds: (performance.now() - started) / 1000 });
            if (!lean) rmSync(directory, { recursive: true, force: true, maxRetries: 3, retryDelay: 100 });
        }
    }
    const executed = timings.length;
    if (executed < selected.length) {
        console.error(`Verification CLI suite deadline exceeded. Unexecuted cases: ${selected.slice(executed).join(", ")}`);
    }
    console.log(`${passed}/${selected.length} passed, ${executed} executed`);
    return { counts: { passed, failed: selected.length - passed, skipped: 0 }, timings };
}
