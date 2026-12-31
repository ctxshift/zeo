import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test, type TestContext } from "node:test";
import { root } from "./runtime.ts";
import { catalog, getSuite, initialBudget } from "./test-catalog.ts";
import { acceptBaseline, groupKey, reportHistory, slowdownPercent, type Group, type Sample } from "./test-history.ts";
import { classifyResult, execute, outputSummary } from "./test-process.ts";
import { applyWslProbe, describeRun, timeSuite } from "./test-runner.ts";

function scratch(t: TestContext) {
    const path = mkdtempSync(join(tmpdir(), "zeo-test-history-"));
    t.after(() => rmSync(path, { recursive: true, force: true }));
    return path;
}

test("catalog is queryable and defines unique suites with budgets and coverage", () => {
    assert.equal(new Set(catalog.map(suite => suite.id)).size, catalog.length);
    for (const suite of catalog) {
        assert.ok(suite.command && suite.compiler && suite.prerequisites && suite.coverage && suite.when);
        assert.ok(suite.budgetSeconds > 0);
    }
    const result = spawnSync(process.execPath, ["scripts/dev.ts", "test", "catalog", "--json", "test:verify"],
        { cwd: root, encoding: "utf8" });
    assert.equal(result.status, 0, result.stderr);
    const [entry] = JSON.parse(result.stdout);
    assert.equal(entry.id, "test:verify");
    assert.match(entry.compiler, /Rust reference/);
    const invalid = spawnSync(process.execPath, ["scripts/dev.ts", "test", "catalog", "missing-suite"],
        { cwd: root, encoding: "utf8" });
    assert.equal(invalid.status, 1);
    assert.match(invalid.stderr, /Unknown test suite/);
});

test("catalog covers the compiler test lanes and documents verification inputs", () => {
    assert.equal(getSuite("test").compiler, "Self-hosted Zeo");
    assert.equal(getSuite("test:rust").compiler, "Rust reference");
    for (const id of ["integration", "check_graph", "cli_code_query", "cli_explain", "cli_guide"]) {
        assert.equal(getSuite(id).command, `mise run test:rust -- --test ${id}`);
    }
    assert.match(getSuite("release-archive").compiler, /Rust reference/);
    assert.match(getSuite("bench:verify-lean").compiler, /Rust reference and self-hosted Zeo/);
    assert.match(getSuite("test:scripts").prerequisites, /Git checkout.*deps:bootstrap/);
    for (const [id, options] of [
        ["compiler-prerequisite-workload", ["--binary", "--out"]],
        ["compiler-driver", ["--seed", "--driver", "--out"]],
        ["native-cross", ["--seed", "--candidate", "--runtime-root", "--out"]],
        ["release-archive", ["--archive", "--expected-version"]],
        ["rehearse-rollback", ["--install", "--rust-archive", "--host", "--revision", "--archive-sha256", "--lsp-version", "--output"]],
        ["check-cutover", ["--evidence", "--revision", "--index-sha256", "--report"]],
    ] as const) {
        const entry = getSuite(id);
        const result = spawnSync(process.execPath, ["scripts/dev.ts", ...entry.command.split(" ").slice(4)],
            { cwd: root, encoding: "utf8" });
        assert.equal(result.status, 0, result.stderr);
        for (const option of options) {
            assert.ok(entry.prerequisites.includes(option));
            assert.ok(result.stdout.includes(option));
        }
    }
    assert.match(getSuite("differential").prerequisites, /LSP.*libclang.*WASI.*Zig.*patched WAC/);
    assert.equal(initialBudget("test:rust", ["--test", "integration", "floats_conversions"]), getSuite("native-float").budgetSeconds);
    assert.equal(initialBudget("precommit", ["self-hosted"]), getSuite("test").budgetSeconds);
    assert.equal(initialBudget("precommit", ["editor"]), getSuite("editor:check").budgetSeconds);
});

test("the default suite and self-hosted precommit share selection and require an explicit compiler", () => {
    const cli = (...args: string[]) => spawnSync(process.execPath, ["scripts/dev.ts", "test", ...args], {
        cwd: root, encoding: "utf8", env: { ...process.env, ZEO_BIN: process.execPath },
    });
    for (const lane of [["test"], ["precommit", "self-hosted"]]) {
        const listed = cli(...lane, "--list");
        assert.equal(listed.status, 0, listed.stderr);
        assert.deepEqual(listed.stdout.trim().split(/\r?\n/), [
            "check", "diagnostics", "native", "native-static-export", "package-tests", "loose-tests",
        ]);
        const missing = cli(...lane);
        assert.equal(missing.status, 1);
        assert.match(missing.stderr, /Supply an already built self-hosted Zeo/);
    }
    const unknown = cli("test", "--compiler", process.execPath, "--case", "missing");
    assert.equal(unknown.status, 1);
    assert.match(unknown.stderr, /Unknown self-hosted test case/);
    const cargoSelector = cli("test", "--test", "cli_help");
    assert.equal(cargoSelector.status, 1);
    assert.match(cargoSelector.stderr, /Unknown option '--test'/);
    const unscoped = cli("precommit");
    assert.equal(unscoped.status, 1);
    assert.match(unscoped.stderr, /self-hosted --compiler PATH \| rust \| editor/);
});

test("Cargo counting aggregates test binaries and ignores filtered cases", () => {
    const summary = outputSummary("cargo");
    for (const line of [
        "test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 24 filtered out; finished in 0.00s",
        "\x1b[32mtest result: ok.\x1b[0m 2 passed; 0 failed; 1 ignored; 0 measured; 33 filtered out; finished in 0.51s",
        "test result: FAILED. 1 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; finished in 1.30s",
        "test slow_probe has been running for over 60 seconds",
        "test failing_probe ... FAILED <1.3s>",
    ]) summary.line(line);
    assert.deepEqual(summary.result(), {
        counts: { passed: 3, failed: 1, skipped: 1 },
        slowTests: [{ name: "slow_probe", seconds: 60, atLeast: true }, { name: "failing_probe", seconds: 1.3 }],
    });
});

test("timed execution forwards argv, retains separate timings and preserves child status", async t => {
    const directory = scratch(t);
    const group = describeRun("test:rust", ["--test", "cli_help"], {});
    const status = await timeSuite(group, async () => {
        await new Promise(resolve => setTimeout(resolve, 20));
        return () => execute(process.execPath, [
            "-e", "if (process.argv[1] !== 'choice & space') process.exit(32); " +
                "console.log('test result: FAILED. 0 passed; 1 failed; 0 ignored;'); process.exit(19)",
            "choice & space",
        ], { format: "cargo" });
    }, { directory });
    assert.equal(status, 19);
    const [report] = reportHistory(30, "test:rust", directory);
    assert.equal(report.failed, 1);
    assert.equal(report.recommendedTimeoutSeconds, 180);
    assert.equal(report.latest.exitCode, 19);
    assert.ok(report.latest.setupSeconds >= 0.015);
    assert.ok(report.latest.executionSeconds! > 0);
    assert.deepEqual(report.latest.counts, { passed: 0, failed: 1, skipped: 0 });
    assert.match(readFileSync(join(directory, readdirSync(directory)[0]), "utf8"), /"schema":2/);
});

test("zero selected Cargo cases fail while listing and setup failure stay distinct", async t => {
    const directory = scratch(t);
    const group = describeRun("test:rust", ["--", "--ignored"], {});
    const setupGroup = { ...group, selection: ["--test", "setup"] };
    const empty = () => ({ exitCode: 0, counts: { passed: 0, failed: 0, skipped: 2 } });
    assert.equal(await timeSuite(group, () => empty, { directory }), 1);
    assert.equal(await timeSuite(group, () => empty, { directory, inspection: true }), 0);
    assert.equal(await timeSuite(setupGroup, () => { throw Error("test setup failure control"); }, { directory }), 1);
    const reports = reportHistory(30, "test:rust", directory);
    const report = reports.find(entry => entry.group.selection[0] === "--")!;
    const setupFailure = reports.find(entry => entry.group.selection[0] === "--test")!;
    assert.equal(report.empty, 1);
    assert.equal(report.inspections, 1);
    assert.equal(setupFailure.failed, 1);
    assert.equal(setupFailure.latest.executionSeconds, null);
    assert.equal(report.successful, 0);
});

test("Node TAP distinguishes a matching case from its empty file wrapper", async t => {
    const fixture = join(scratch(t), "sample.test.mjs");
    writeFileSync(fixture, "import { test } from 'node:test'; test('known case', () => {});\n");
    const env = { ...process.env };
    delete env.NODE_TEST_CONTEXT;
    for (const [pattern, passed] of [["known", 1], ["missing", 0]] as const) {
        const result = await execute(process.execPath,
            ["--test", "--test-reporter=tap", "--test-name-pattern", pattern, fixture], { env, format: "node" });
        assert.equal(result.exitCode, 0);
        assert.equal(result.counts?.passed, passed);
    }
});

test("Node spec output supplies editor counts and slow tests", () => {
    const summary = outputSummary("node");
    for (const line of ["✔ editor package (1001ms)", "ℹ pass 8", "ℹ fail 0", "ℹ skipped 1", "ℹ todo 2"]) {
        summary.line(line);
    }
    assert.deepEqual(summary.result(), {
        counts: { passed: 8, failed: 0, skipped: 3 }, slowTests: [{ name: "editor package", seconds: 1.001 }],
    });
});

test("the editor's reporter exposes whether a test name matched", async () => {
    const cwd = join(root, "editors/vscode");
    const { scripts } = JSON.parse(readFileSync(join(cwd, "package.json"), "utf8"));
    const command = scripts.test.split(" && ").find((part: string) => part.startsWith("node --test "));
    assert.ok(command);
    const testOptions = command.split(" ").filter((arg: string) => arg.startsWith("--"));
    const env = { ...process.env };
    delete env.NODE_TEST_CONTEXT;
    for (const [pattern, passed] of [["package enables", 1], ["unmatched editor case", 0]] as const) {
        const result = await execute(process.execPath,
            [...testOptions, "--test-name-pattern", pattern, "test/package.test.mjs"], { cwd, env, format: "node" });
        assert.equal(result.exitCode, 0);
        assert.equal(result.counts?.passed, passed);
        assert.deepEqual(classifyResult(result), passed ? { status: "passed", exitCode: 0 } : { status: "empty", exitCode: 1 });
    }
});

test("inherited Node name filters run and group distinct test selections", async t => {
    const fixture = join(scratch(t), "selection.test.mjs");
    writeFileSync(fixture, "import { test } from 'node:test'; test('alpha', () => {}); test('beta', () => {});\n");
    const groups: Group[] = [];
    for (const [pattern, passed] of [["alpha", 1], ["alpha|beta", 2]] as const) {
        const env: NodeJS.ProcessEnv = { ...process.env, NODE_OPTIONS: `--test-name-pattern=${pattern}` };
        delete env.NODE_TEST_CONTEXT;
        const result = await execute(process.execPath, ["--test", "--test-reporter=tap", fixture], { env, format: "node" });
        assert.equal(result.exitCode, 0);
        assert.equal(result.counts?.passed, passed);
        groups.push(describeRun("test:scripts", [], env));
    }
    assert.notEqual(groupKey(groups[0]), groupKey(groups[1]));
    assert.match(groups[0].nodeOptions!, /^[a-f0-9]{16}$/);
});

test("WSL partitions a fixed guest toolchain probe by the declared override", () => {
    const probe = "x86_64\n8\n3\n2\nrustc 1.91.1\ncargo 1.91.1\ncc version\n";
    const groups = ["tool-a", "tool-b"].map(override => {
        const env = { ZEO_TEST_TOOLCHAIN: override };
        const group = describeRun("test:linux", [], env, "win32");
        applyWslProbe(group, [], probe, env);
        assert.equal(group.arch, "x64");
        assert.equal(group.concurrency.tests, "2");
        assert.equal(group.concurrency.build, "3");
        return group;
    });
    assert.notEqual(groupKey(groups[0]), groupKey(groups[1]));
    assert.match(groups[0].toolchain, /^wsl [a-f0-9]{16}$/);
});

function storeSample(directory: string, group: Group, sequence: number, seconds: number,
    overrides: Partial<Sample> = {}, schema = 2) {
    const entry: Sample = {
        kind: "sample", id: `00000000-0000-0000-0000-${String(sequence).padStart(12, "0")}`,
        completedAt: new Date(Date.UTC(2026, 0, 1, 0, 0, sequence)).toISOString(),
        group, setupSeconds: 2, executionSeconds: seconds, exitCode: 0, status: "passed",
        counts: { passed: 1, failed: 0, skipped: 0 }, slowTests: [], ...overrides,
    };
    writeFileSync(join(directory, `${entry.id}.json`), JSON.stringify({ schema, ...entry }));
    return entry;
}

test("history uses comparable successful samples and keeps a slowdown until acceptance", t => {
    const directory = scratch(t);
    const group = describeRun("test:rust", ["--test", "cli_help"], {});
    writeFileSync(join(directory, "incomplete.tmp"), "{");
    for (const [i, seconds] of [8, 9, 10, 11, 12].entries()) storeSample(directory, group, i + 1, seconds);
    const slow = storeSample(directory, group, 6, 20);
    const recovery = storeSample(directory, group, 7, 10);
    const failed = storeSample(directory, group, 8, 99, { status: "failed", exitCode: 19 });
    storeSample(directory, { ...group, cache: "cold" }, 9, 70);
    storeSample(directory, { ...group, platform: "linux-wsl2" }, 10, 50);
    storeSample(directory, { ...group, arch: group.arch === "arm64" ? "x64" : "arm64" }, 11, 35);
    storeSample(directory, { ...group, profile: "release" }, 12, 40);
    storeSample(directory, { ...group, selection: ["--test", "lsp"] }, 13, 40);
    storeSample(directory, { ...group, toolchain: "alternate" }, 14, 40);
    storeSample(directory, { ...group, concurrency: { ...group.concurrency, tests: "1" } }, 15, 40);
    const [report, ...others] = reportHistory(30, "test:rust", directory);
    assert.equal(others.length, 7);
    assert.deepEqual(others.map(other => other.recommendedTimeoutSeconds), [180, 180, 180, 180, 300, 180, 180]);
    assert.deepEqual(report.executionSeconds, { median: 10, p95: 20 });
    assert.deepEqual(report.setupSeconds, { median: 2, p95: 2 });
    assert.equal(report.baseline?.executionSeconds.p95, 12);
    assert.equal(report.recommendedTimeoutSeconds, 21);
    assert.equal(report.latestSlowdown?.id, slow.id);
    assert.equal(report.latestSuccessfulId, recovery.id);
    assert.equal(reportHistory(100, "test:rust", directory)[0].slowdownCount, 0);
    assert.throws(() => acceptBaseline(failed.id, directory), /successful sample ID/);
    assert.throws(() => acceptBaseline(others[0].latest.id, directory), /Need 5 successful/);
    acceptBaseline(recovery.id, directory);
    const accepted = reportHistory(30, "test:rust", directory)[0];
    assert.equal(accepted.baseline?.accepted, true);
    assert.equal(accepted.baseline?.through, recovery.id);
    assert.equal(accepted.slowdownCount, 0);
    assert.equal(accepted.recommendedTimeoutSeconds, 33);
});

test("historical Cargo samples follow test:rust while self-hosted samples keep test", t => {
    const directory = scratch(t);
    const rust = describeRun("test:rust", ["--test", "cli_help"], {});
    const legacy = storeSample(directory, { ...rust, suite: "test" }, 1, 6, {}, 1);
    storeSample(directory, rust, 2, 7);
    const selfHosted = describeRun("test", ["--compiler", "candidate.exe"], { CARGO_BUILD_JOBS: "3" });
    storeSample(directory, selfHosted, 3, 2);
    const [reference] = reportHistory(30, "test:rust", directory);
    const [candidate] = reportHistory(30, "test", directory);
    assert.equal(reference.successful, 2);
    assert.equal(reference.recommendedTimeoutSeconds, getSuite("cli-help").budgetSeconds);
    assert.equal(candidate.successful, 1);
    assert.equal(candidate.group.profile, "iteration");
    assert.match(candidate.group.selection[1], /^#[a-f0-9]{16}$/);
    assert.equal(candidate.group.concurrency.build, "default");
    assert.equal(JSON.parse(readFileSync(join(directory, `${legacy.id}.json`), "utf8")).group.suite, "test");
});

test("a setup-only slowdown remains visible in a comparable timing group", t => {
    const directory = scratch(t);
    const group = describeRun("test", [], {});
    for (let i = 1; i <= 5; i++) storeSample(directory, group, i, 5);
    storeSample(directory, group, 6, 5, { setupSeconds: 20, slowdownPercent: 30 });
    assert.equal(reportHistory(30, "test", directory)[0].slowdownCount, 1);
    assert.equal(reportHistory(300, "test", directory)[0].latestSlowdownPercent, 30);
});

test("timing dimensions reflect arguments without storing path-bearing values", () => {
    const args = ["--profile=release", "-j2", "--", "--test-threads", "1", join(tmpdir(), "sample")];
    const group = describeRun("test:linux", args, { ZEO_TEST_CACHE_STATE: "warm", MISE_JOBS: "3" }, "win32");
    assert.equal(group.platform, "linux-wsl2");
    assert.equal(group.profile, "release");
    assert.equal(group.cache, "warm");
    assert.equal(group.concurrency.build, "2");
    assert.equal(group.concurrency.tests, "1");
    assert.equal(group.concurrency.task, "3");
    assert.match(group.selection.at(-1)!, /^#[a-f0-9]{16}$/);
    assert.throws(() => describeRun("test", [], { ZEO_TEST_CACHE_STATE: "some" }), /cold, warm, or unknown/);
    assert.equal(slowdownPercent({ ZEO_TEST_SLOWDOWN_PERCENT: "22.5" }), 22.5);
    assert.throws(() => slowdownPercent({ ZEO_TEST_SLOWDOWN_PERCENT: "none" }), /positive number/);
});
