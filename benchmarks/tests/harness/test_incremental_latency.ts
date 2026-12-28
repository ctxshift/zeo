import assert from "node:assert/strict";
import { mkdtempSync, readFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import { expectedBehavior, latencyFixture, parserSize } from "../../fixtures/generators/incremental_latency.ts";
import { checkStats, completeDistribution, diagnostics, requireExit, validateTrace } from "../../src/build/incremental_latency.ts";

test("latency fixture edits preserve callers and restore original bytes", () => {
    const work = mkdtempSync(join(tmpdir(), "zeo-latency-"));
    const { writeRevision } = latencyFixture(join(work, "small"), "atomics");
    const edited = join(work, "small", "src", "main.zeo");
    const original = readFileSync(edited, "utf8");
    writeRevision("private");
    const privateEdit = readFileSync(edited, "utf8");
    assert.equal(privateEdit, original.replace("{ return 0; }", "{ return 1; }"));
    assert.notEqual(privateEdit, original);
    writeRevision("public");
    assert.match(readFileSync(edited, "utf8"), /pub fn adjust\(input: u16\)/);
    writeRevision("invalid");
    assert.match(readFileSync(edited, "utf8"), /calibration\(\) -> i32 \{ return true; \}/);
    writeRevision("original");
    assert.equal(readFileSync(edited, "utf8"), original);
    assert.deepEqual(expectedBehavior("atomics", "private", 13), { exit: 43, checksum: null });

    const app = join(work, "app");
    const parser = latencyFixture(app, "parser");
    const caller = join(app, "src", "part0", "run.zeo");
    const source = readFileSync(caller, "utf8");
    assert.match(source, /parser\.adjust\(0\)/);
    parser.writeRevision("public");
    assert.equal(readFileSync(caller, "utf8"), source);
    const rounds = 13;
    const checksum = expectedBehavior("parser", "original", rounds).checksum!;
    assert.equal(expectedBehavior("parser", "private", rounds).checksum, checksum + parserSize.modules * rounds);
    assert.equal(expectedBehavior("parser", "public", rounds).checksum, checksum + 2 * parserSize.modules * rounds);
});

test("invalid process results and incomplete sample series are rejected", () => {
    const result = { args: ["zeo"], stdout: "stdout.log", stderr: "stderr.log", exit: 0, exitSignal: null,
        timedOut: false, interrupted: false, launchError: undefined, wall_seconds: 0.02 };
    requireExit(result, 0);
    for (const fault of [{ timedOut: true }, { interrupted: true }, { launchError: "no executable" },
        { exitSignal: "SIGTERM" } as const, { exit: 1 }, { wall_seconds: NaN }]) {
        assert.throws(() => requireExit({ ...result, ...fault }, 0));
    }
    assert.deepEqual(completeDistribution([9, 13, 10], 3), { samples: 3, median: 10, min: 9, max: 13, mad: 1 });
    assert.throws(() => completeDistribution([9, 13], 3), /incomplete sample series/);
    assert.throws(() => completeDistribution([9, NaN, 10], 3), /invalid or missing measurement/);
});

test("missing or contradictory trace and diagnostic records invalidate the sample", () => {
    const trace = {
        kind: "zeo.build.trace.v1", success: true, complete: true, critical_path_wall_ns: 10,
        generated_files: 0, generated_bytes: 0, frontend_cache_hits: 0, frontend_cache_misses: 0,
        object_hits: 0, object_misses: 0, link_hits: 0, link_misses: 0, executable_bytes: null,
        sampled_peak_scratch_bytes: null, scratch_samples: null, scratch_failed_samples: null,
        retained_cache_bytes: null, peak_compiler_resident_bytes: null, slow_units: [],
        phases: { check_definition: { wall_ns: 10, calls: 2, compiler_cpu_ns: 8, child_cpu_ns: 0, child_samples: 0, child_missing: 0 } },
    } as const;
    const observed = { ...trace, slow_units: [...trace.slow_units] };
    assert.equal(validateTrace(observed, "check", true, 0.02), observed);
    assert.throws(() => validateTrace(null, "check", true, 0.02), /missing or invalid/);
    assert.throws(() => validateTrace({ ...observed, complete: false }, "check", true, 0.02), /missing or invalid/);
    assert.throws(() => validateTrace({ ...observed, critical_path_wall_ns: 11 }, "check", true, 0.02), /wall time/);
    assert.throws(() => validateTrace({ ...observed, object_hits: -1 }, "check", true, 0.02), /invalid counter/);
    assert.throws(() => validateTrace({ ...observed, link_hits: 1 }, "check", true, 0.02), /performed a native build/);
    assert.throws(() => validateTrace(observed, "build", true, 0.02), /did not account for objects/);

    const stats = { kind: "zeo.check.cache.v1", mode: "production", prior: "missing", eligible: 1, ineligible: 2,
        eligible_hits: 0, eligible_checks: 1, stateful: 0, resolver_ns: 7, checker_ns: 3 };
    const production = JSON.stringify(stats);
    const tests = JSON.stringify({ ...stats, mode: "tests" });
    assert.equal(checkStats(`${production}\n${tests}`, observed).length, 2);
    assert.throws(() => checkStats(`${production}\n${production}`, observed), /both manifest check views/);
    assert.throws(() => checkStats(`${production}\n${tests}`, { ...observed, phases: {} }), /checks do not match/);

    const fallback = ["production", "tests"].map(mode => JSON.stringify({ ...stats, mode, prior: "unavailable",
        eligible: 0, ineligible: 0, eligible_checks: 0 })).join("\n");
    const full = { ...observed, phases: { check: observed.phases.check_definition } };
    assert.equal(checkStats(fallback, full, "darwin").length, 2);
    assert.throws(() => checkStats(fallback, observed, "darwin"), /full manifest checks/);
    assert.throws(() => checkStats(fallback, full, "linux"), /invalid check cache state/);
    assert.throws(() => checkStats(fallback.replace("unavailable", "loaded"), full, "darwin"), /invalid check cache state/);
    assert.throws(() => checkStats(fallback.replace('"stateful":0', '"stateful":1'), full, "darwin"), /cache activity/);

    const rejection = '{"diagnostics":[{"severity":"error","message":"expected i32, found bool"}]}';
    assert.equal(diagnostics(rejection, true).length, 1);
    assert.throws(() => diagnostics("", true), /missing i32\/bool rejection/);
    assert.throws(() => diagnostics(rejection, false), /successful command emitted errors/);
    assert.throws(() => diagnostics('{"diagnostics":null}', false), /invalid diagnostic batch/);
});
