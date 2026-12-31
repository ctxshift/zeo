import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { parseArgs } from "node:util";
import { asyncExports } from "./async_exports.ts";
import { asyncImports } from "./async_imports.ts";
import { futuresStreams } from "./futures_streams.ts";
import { witCollections } from "./wit_collections.ts";
import { witResources } from "./wit_resources.ts";
import { witTypes } from "./wit_types.ts";
import { command, read, succeed, toolchain, Workspace } from "./support.ts";

const root = resolve(import.meta.dirname, "../..");
const suites = {
    async_exports: asyncExports, async_imports: asyncImports, futures_streams: futuresStreams,
    wit_collections: witCollections, wit_resources: witResources, wit_types: witTypes,
};
const inventory = Object.entries(suites).flatMap(([suite, cases]) =>
    Object.entries(cases).map(([name, run]) => ({ suite, id: `${suite}::${name}`, run })));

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
    const artifactRoot = join(root, "artifacts/wasi-wit");
    mkdirSync(artifactRoot, { recursive: true });
    const evidence = mkdtempSync(join(artifactRoot, "run-"));
    console.log(`WASI/WIT logs ${evidence}`);
    const deadline = performance.now() + 600_000;
    const setupLog = join(evidence, "setup.log");
    const probe = join(root, "tests/wasi-wit/fixtures/wit_resources/custom_wit_world_is_resolved_before_component_linking/main.zeo");
    const source = command(compiler, ["source", probe], root, deadline, setupLog, 10_000);
    assert.ok(source.status === 0 && source.stdout === read(probe) && !source.stderr,
        `expected a self-hosted Zeo compiler at ${compiler}\n${source.output}`);
    const info = succeed(command(compiler, ["--build-info"], root, deadline, setupLog, 10_000));
    process.stdout.write(info.stdout);
    console.log(`compiler SHA-256 ${createHash("sha256").update(readFileSync(compiler)).digest("hex")}`);
    const resolveTool = toolchain(compiler, root, setupLog);

    let passed = 0;
    let executed = 0;
    for (const { id, run } of selected) {
        const start = performance.now();
        if (start >= deadline) break;
        const caseDeadline = Math.min(start + 120_000, deadline);
        const directory = mkdtempSync(join(tmpdir(), "zeo-wit-"));
        const log = join(evidence, `${id.replace("::", "-")}.log`);
        executed++;
        try {
            run(new Workspace(directory, caseDeadline, log, resolveTool));
            assert.ok(performance.now() < caseDeadline, "case deadline exceeded");
            passed++;
            console.log(`PASS ${id} (${Math.round(performance.now() - start)} ms)`);
        } catch (error) {
            const detail = error instanceof Error ? error.message : String(error);
            console.error(`FAIL ${id}\n${detail.slice(0, 2_000)}\nLog ${log}`);
        } finally {
            rmSync(directory, { recursive: true, force: true, maxRetries: 3, retryDelay: 100 });
        }
    }
    console.log(`${passed}/${selected.length} passed, ${executed} executed`);
    assert.ok(performance.now() < deadline, "WASI/WIT suite deadline exceeded");
    return passed === selected.length ? 0 : 1;
}

try {
    process.exitCode = main();
} catch (error) {
    console.error(error instanceof Error ? error.message : error);
    process.exitCode = 1;
}
