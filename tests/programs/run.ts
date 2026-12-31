import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { appendFileSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { delimiter, join, resolve } from "node:path";
import { parseArgs } from "node:util";
import { configureLibclang } from "../../scripts/cli/runtime.ts";
import { cases as borrows } from "./borrows.ts";
import { cases as cli_basics } from "./cli_basics.ts";
import { cases as dispatch } from "./dispatch.ts";
import { cases as ergonomics } from "./ergonomics.ts";
import { cases as floats_conversions } from "./floats_conversions.ts";
import { cases as integers } from "./integers.ts";
import { cases as loops_compound } from "./loops_compound.ts";
import { cases as modules_packages } from "./modules_packages.ts";
import { cases as resources } from "./resources.ts";
import { cases as results_defer } from "./results_defer.ts";
import { cases as variants_aggregates } from "./variants_aggregates.ts";
import { describe, read, root, succeed, testContext } from "./support.ts";

const suites = {
    borrows, cli_basics, dispatch, ergonomics, floats_conversions, integers,
    loops_compound, modules_packages, resources, results_defer, variants_aggregates,
};
const inventory = Object.entries(suites).flatMap(([suite, cases]) =>
    Object.entries(cases).map(([name, test]) => ({ suite, id: `suite::programs::${suite}::${name}`, test })));

function main(): number {
    const { values } = parseArgs({ options: {
        compiler: { type: "string" }, list: { type: "boolean" },
        suite: { type: "string", multiple: true }, case: { type: "string", multiple: true },
    } });
    if (values.list) {
        assert.equal(Object.keys(values).length, 1, "--list takes no other options");
        for (const { id } of inventory) console.log(id);
        return 0;
    }
    assert.ok(values.compiler, "--compiler PATH is required");
    const requestedSuites = values.suite ?? [];
    const requestedCases = values.case ?? [];
    assert.equal(new Set(requestedSuites).size, requestedSuites.length, "duplicate suite names");
    assert.equal(new Set(requestedCases).size, requestedCases.length, "duplicate case IDs");
    for (const suite of requestedSuites) assert.ok(Object.hasOwn(suites, suite), `unknown suite ${suite}`);
    for (const id of requestedCases) assert.ok(inventory.some(entry => entry.id === id), `unknown case ${id}`);
    const selected = inventory.filter(({ suite, id }) => requestedSuites.length + requestedCases.length === 0
        || requestedSuites.includes(suite) || requestedCases.includes(id));
    assert.ok(selected.length, "selection contains no cases");

    const compiler = realpathSync(resolve(values.compiler));
    const artifactRoot = join(root, "artifacts/programs");
    mkdirSync(artifactRoot, { recursive: true });
    const evidence = mkdtempSync(join(artifactRoot, "run-"));
    console.log(`Program logs ${evidence}`);
    const deadline = performance.now() + 1_200_000;
    const setupLog = join(evidence, "setup.log");
    const setup = testContext(compiler, evidence, deadline, setupLog);
    const probe = "tests/fixtures/minimal.zeo";
    const source = setup.zeo(["source", probe]);
    assert.ok(source.status === 0 && source.stdout === read(join(root, probe)) && !source.stderr,
        `expected a self-hosted Zeo compiler at ${compiler}\n${describe(source)}`);
    const info = setup.zeo(["--build-info"]);
    succeed(info);
    const identity = `${info.stdout}compiler SHA-256 ${createHash("sha256").update(readFileSync(compiler)).digest("hex")}\n`;
    process.stdout.write(identity);
    appendFileSync(setupLog, identity);
    configureLibclang();
    if (process.platform === "win32") {
        const sdk = setup.exec(process.execPath, [join(root, "scripts/dev.ts"), "env"]);
        succeed(sdk);
        const { PATH, Path, ...variables } = JSON.parse(sdk.stdout);
        const configuredPath = PATH ?? Path;
        assert.ok(Array.isArray(configuredPath), "Windows SDK setup did not return PATH");
        Object.assign(process.env, variables, { PATH: configuredPath.join(delimiter) });
    }

    let passed = 0;
    let executed = 0;
    let unavailable = 0;
    let explicitUnavailable = 0;
    for (const { id, test } of selected) {
        const start = performance.now();
        if (start >= deadline) break;
        const reason = typeof test === "function" ? undefined : test.unavailable();
        if (reason) {
            unavailable++;
            if (requestedCases.includes(id)) explicitUnavailable++;
            console.log(`UNAVAILABLE ${id} (${reason})`);
            continue;
        }
        const run = typeof test === "function" ? test : test.run;
        const directory = mkdtempSync(join(tmpdir(), "zeo-prog-"));
        const log = join(evidence, `${id.split("::").slice(2).join("-")}.log`);
        const caseDeadline = Math.min(start + 120_000, deadline);
        executed++;
        try {
            run(testContext(compiler, directory, caseDeadline, log));
            assert.ok(performance.now() < caseDeadline, "case deadline exceeded");
            rmSync(directory, { recursive: true, force: true, maxRetries: 3, retryDelay: 100 });
            passed++;
            console.log(`PASS ${id} (${Math.round(performance.now() - start)} ms)`);
        } catch (error) {
            const detail = error instanceof Error ? (error.stack ?? error.message) : String(error);
            appendFileSync(log, `\n${detail}\nFixtures ${directory}\n`);
            console.error(`FAIL ${id}\n${detail.slice(0, 1_200)}\nLog ${log}\nFixtures ${directory}`);
        }
    }
    console.log(`${passed}/${executed} passed, ${unavailable} unavailable, ${selected.length - executed - unavailable} unexecuted (${selected.length} selected)`);
    return executed > 0 && passed === executed && explicitUnavailable === 0
        && executed + unavailable === selected.length && performance.now() < deadline ? 0 : 1;
}

try {
    process.exitCode = main();
} catch (error) {
    console.error(error instanceof Error ? error.message : error);
    process.exitCode = 1;
}
