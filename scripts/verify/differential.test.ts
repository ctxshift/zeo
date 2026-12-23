import { strict as assert } from "node:assert";
import { spawnSync } from "node:child_process";
import { join } from "node:path";
import { test } from "node:test";
import { root } from "../cli/runtime.ts";
import { cargoExecutables, compare, exclude, listTests, parseRun } from "./differential-results.ts";

const summary = (passed: number, failed: number, ignored = 0) =>
    "test result: " + (failed ? "FAILED" : "ok") + ". " + passed + " passed; " + failed + " failed; " +
    ignored + " ignored; 0 measured; 0 filtered out; finished in 0.00s\n";

test("dev CLI exposes the differential command and requires a candidate LSP for CLI help", () => {
    const args = [join(root, "scripts/dev.ts"), "verify", "differential"];
    const help = spawnSync(process.execPath, [...args, "--help"], { encoding: "utf8" });
    assert.equal(help.status, 0, help.stderr);
    assert.match(help.stdout, /usage: verify differential/);
    const missingLsp = spawnSync(process.execPath, [...args, "--suite", "cli_help", "--candidate", "candidate"],
        { encoding: "utf8" });
    assert.equal(missingLsp.status, 2, missingLsp.stderr);
    assert.match(missingLsp.stderr, /--candidate-lsp is required/);
});

test("only runnable Cargo integration and compiler artifacts are selected", () => {
    const artifact = (kind: string, name: string, executable: string, isTest: boolean) => ({
        reason: "compiler-artifact", target: { kind: [kind], name }, profile: { test: isTest }, executable,
    });
    const output = [
        artifact("bin", "zeo", "/test/zeo-unit", true),
        artifact("bin", "zeo", "/test/zeo", false),
        artifact("test", "cli_help", "/test/harness", true),
        { reason: "build-finished", success: true },
    ].map(row => JSON.stringify(row)).join("\n");
    const { tests, binaries } = cargoExecutables(output);
    assert.deepEqual([...binaries], [["zeo", "/test/zeo"]]);
    assert.deepEqual([...tests], [["cli_help", "/test/harness"]]);
    assert.equal(exclude("lsp", "surface_parity::vocabulary"), true);
    assert.equal(exclude("integration", "suite::build_steps::host_tool"), true);
    assert.equal(exclude("integration", "suite::build_steps::host_tool_behavior"), false);
});

test("reports both passes, all failure pairings, skips and diagnostic symptoms", () => {
    const names = ["pass", "candidate", "reference", "shared", "wac", "lean"];
    const ignored = new Map([["lean", "optional Lean"]]);
    const log = (failed: string[]) => [
        ...names.map(name => "test " + name + " ... " +
            (name === "lean" ? "ignored, needs the pinned Lean installation" : failed.includes(name) ? "FAILED" : "ok")),
        "",
        "successes:",
        "---- wac stdout ----",
        "zeo test skipped coverage: WAC",
        "failures:",
        ...failed.flatMap(name => ["---- " + name + " stdout ----", "error[EDEV]: type checking is not implemented",
            "test injected ... ok"]),
        summary(3, 2, 1),
    ].join("\n");
    const candidate = parseRun(log(["candidate", "shared"]), 101, names, ignored);
    const reference = parseRun(log(["reference", "shared"]), 101, names, ignored);
    const rows = compare("interop", names, candidate, reference);
    assert.deepEqual(rows.map(row => row.comparison), [
        "both pass", "candidate failure", "reference failure", "shared failure", "skipped", "skipped",
    ]);
    assert.deepEqual(rows[1].candidate.failure, {
        symptom: "unsupported type checking",
        codes: ["EDEV"],
        excerpt: "error[EDEV]: type checking is not implemented | test injected ... ok",
    });
    assert.equal(rows[4].candidate.skip, "WAC");
    assert.equal(rows[5].reference.skip, "optional Lean");
});

test("records concise failure excerpts and omits empty details", () => {
    const names = ["asserted", "capped", "empty"];
    const longDetail = "x".repeat(320);
    const log = [
        ...names.map(name => "test " + name + " ... FAILED"),
        "",
        "failures:",
        "---- asserted stdout ----",
        "thread 'asserted' (1234) panicked at tests\\suite\\demo.rs:12:5:",
        "assertion `left == right` failed",
        "  left: Number(-32601)",
        " right: -32800",
        "note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace",
        "---- capped stdout ----",
        "thread 'capped' (42) panicked at tests\\suite\\long.rs:9:1:",
        longDetail,
        "stack backtrace:",
        "   0: ignored",
        summary(0, 3),
    ].join("\n");
    const parsed = parseRun(log, 101, names, new Map());
    assert.deepEqual(parsed.get("asserted")?.failure, {
        symptom: "other assertion",
        codes: [],
        excerpt: "panicked at tests\\suite\\demo.rs:12:5: | assertion `left == right` failed | left: Number(-32601) | right: -32800",
    });
    const capped = parsed.get("capped")?.failure?.excerpt;
    assert.ok(capped && capped.length <= 280 && capped.endsWith("..."));
    assert.match(capped, /^panicked at tests\\suite\\long\.rs:9:1: \| x+/);
    assert.deepEqual(parsed.get("empty")?.failure, {
        symptom: "other assertion",
        codes: [],
    });
});

test("rejects incomplete listings, partial runs, and inconsistent exit or skip states", () => {
    assert.deepEqual(listTests("one: test\n\n1 test, 0 benchmarks\n"), ["one"]);
    assert.deepEqual(listTests("0 tests, 0 benchmarks\n"), []);
    assert.throws(() => listTests("one: test\n\n2 tests, 0 benchmarks\n"), /Incomplete/);
    assert.throws(() => listTests("one: test\none: test\n\n2 tests, 0 benchmarks\n"), /Incomplete/);
    assert.throws(() => parseRun("test one ... ok\n", 0, ["one"], new Map()), /summary/);
    assert.throws(() => parseRun(summary(0, 0), 0, ["one"], new Map()), /Incomplete/);
    assert.throws(() => parseRun("test one ... ok\n" + summary(1, 0), 0, ["one", "two"], new Map()), /Incomplete/);
    assert.throws(() => parseRun("test one ... ok\n" + summary(1, 0), 101, ["one"], new Map()), /disagree/);
    assert.throws(() => parseRun("test one ... ignored\n" + summary(0, 0, 1), 0, ["one"], new Map()), /skip state/);
});
