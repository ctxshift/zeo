import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { delimiter, join, resolve } from "node:path";
import { parseArgs } from "node:util";
import { configureLibclang } from "../../scripts/cli/runtime.ts";
import { checkGraph } from "./check-graph.ts";
import { codeQuery } from "./code-query.ts";
import { explain } from "./explain.ts";
import { fetchCases } from "./fetch.ts";
import { guide } from "./guide.ts";
import { help } from "./help.ts";
import { root, testContext } from "./support.ts";

const suites = {
    check_graph: checkGraph, cli_code_query: codeQuery, cli_explain: explain,
    cli_guide: guide, cli_help: help, cli_fetch: fetchCases,
};
const inventory = Object.entries(suites).flatMap(([suite, cases]) =>
    Object.entries(cases).map(([name, run]) => ({ suite, id: `${suite}::${name}`, run })));
const nativeCase = "cli_guide::overview_example_typechecks_and_runs_its_test_without_dependencies";

function configureWindowsSdk(): void {
    const setup = spawnSync(process.execPath, [join(root, "scripts/dev.ts"), "env"], {
        cwd: root, encoding: "utf8", timeout: 30_000, killSignal: "SIGKILL", windowsHide: true,
    });
    assert.equal(setup.status, 0, `Windows SDK setup failed: ${setup.error ?? setup.stderr}`);
    const { PATH, Path, ...variables } = JSON.parse(setup.stdout);
    const configuredPath = PATH ?? Path;
    assert.ok(Array.isArray(configuredPath), "Windows SDK setup did not return PATH");
    Object.assign(process.env, variables, { PATH: configuredPath.join(delimiter) });
}

function main(): number {
    const { values } = parseArgs({ options: {
        compiler: { type: "string" }, lsp: { type: "string" }, list: { type: "boolean" },
        suite: { type: "string", multiple: true }, case: { type: "string", multiple: true },
    } });
    if (values.list) {
        assert.equal(Object.keys(values).length, 1, "--list takes no other options");
        for (const { id, run } of inventory) {
            console.log(typeof run === "string" ? `${id} [Rust reference only: ${run}]` : id);
        }
        return 0;
    }

    assert.ok(values.compiler && values.lsp, "both --compiler PATH and --lsp PATH are required");
    const requestedSuites = values.suite ?? [];
    const requestedCases = values.case ?? [];
    for (const suite of requestedSuites) assert.ok(Object.hasOwn(suites, suite), `unknown suite ${suite}`);
    for (const id of requestedCases) {
        const entry = inventory.find(candidate => candidate.id === id);
        assert.ok(entry, `unknown case ${id}`);
        assert.ok(typeof entry.run !== "string", `${id} is Rust reference only: ${entry.run}`);
    }
    const selected = inventory.filter(({ suite, id }) =>
        requestedSuites.length + requestedCases.length === 0 || requestedSuites.includes(suite) || requestedCases.includes(id));
    const runnable = selected.filter(entry => typeof entry.run !== "string");
    assert.ok(runnable.length, "selection contains no runnable cases");

    const compiler = resolve(values.compiler);
    const lsp = resolve(values.lsp);
    for (const [label, path] of [["compiler", compiler], ["lsp", lsp]]) {
        console.log(`${label} SHA-256 ${createHash("sha256").update(readFileSync(path)).digest("hex")} ${path}`);
    }
    if (runnable.some(({ suite }) => suite === "check_graph")) configureLibclang();
    if (process.platform === "win32" && runnable.some(({ id }) => id === nativeCase)) configureWindowsSdk();
    process.env.ZEO_VERIFY_SEMANTICS ??= join(root, "verification", "lean");

    const suiteDeadline = performance.now() + 300_000;
    let passed = 0;
    for (const { id, run } of runnable) {
        assert.ok(typeof run === "function");
        const start = performance.now();
        const deadline = Math.min(start + 120_000, suiteDeadline);
        const directory = mkdtempSync(join(tmpdir(), "zeo-cli-"));
        try {
            run(testContext(compiler, lsp, directory, deadline));
            assert.ok(performance.now() <= deadline, "case deadline exceeded");
            passed++;
            console.log(`PASS ${id} (${Math.round(performance.now() - start)} ms)`);
        } catch (error) {
            console.error(`FAIL ${id}\n${error instanceof Error ? error.stack : error}`);
        } finally {
            rmSync(directory, { recursive: true, force: true, maxRetries: 3, retryDelay: 100 });
        }
        if (performance.now() >= suiteDeadline) break;
    }
    console.log(`${passed}/${runnable.length} passed, ${selected.length - runnable.length} Rust reference only`);
    assert.ok(performance.now() < suiteDeadline, "CLI suite deadline exceeded");
    return passed === runnable.length ? 0 : 1;
}

try {
    process.exitCode = main();
} catch (error) {
    console.error(error instanceof Error ? error.message : error);
    process.exitCode = 1;
}
