import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { appendFileSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { delimiter, join, resolve } from "node:path";
import { parseArgs } from "node:util";
import { configureLibclang } from "../../scripts/cli/runtime.ts";
import { describe, integrationContext, read, root, succeed, testContext, type Context } from "./support.ts";
import { cases as comptime } from "./generics/comptime.ts";
import { cases as genericInterfaces } from "./generics/interfaces.ts";
import { cases as reflection } from "./generics/reflection.ts";
import { cases as specialize } from "./generics/specialize.ts";
import { cases as typesAndCache } from "./generics/types_and_cache.ts";
import { cases as closures } from "./closures.ts";
import { cases as interfaces } from "./interfaces.ts";
import { cases as interior } from "./interior.ts";
import { cases as permissions } from "./permissions.ts";
import { cases as statics } from "./statics.ts";
import { cases as asyncTasks } from "./async_tasks.ts";
import { cases as cancellation } from "./cancellation.ts";
import { cases as cpu } from "./cpu.ts";
import { cases as scopedTasks } from "./scoped_tasks.ts";
import { cases as sync } from "./sync.ts";
import { cases as buffersAllocators } from "./memory/buffers_allocators.ts";
import { cases as jitExec } from "./memory/jit_exec.ts";
import { cases as nestedLeases } from "./memory/nested_leases.ts";
import { cases as rawBorrow } from "./memory/raw_borrow.ts";
import { cases as rawOps } from "./memory/raw_ops.ts";
import { cases as regions } from "./memory/regions.ts";
import { cases as slices } from "./memory/slices.ts";
import { cases as typedPtr } from "./memory/typed_ptr.ts";
import { cases as typedSlices } from "./memory/typed_slices.ts";
import { cases as hostIo } from "./host_io.ts";
import { cases as map } from "./map.ts";
import { cases as net } from "./net.ts";
import { cases as osPrimitives } from "./os_primitives.ts";
import { cases as text } from "./text.ts";
import { cases as fmt } from "./fmt.ts";
import { cases as formatting } from "./formatting.ts";
import { cases as init } from "./init.ts";
import { cases as panicLocations } from "./panic_locations.ts";
import { cases as running } from "./running.ts";
import { cases as sourceTools } from "./source_tools.ts";
import { cases as testing } from "./testing.ts";
import { cases as buildCache } from "./build_cache.ts";
import { cases as buildSteps } from "./build_steps.ts";
import { cases as metrics } from "./metrics.ts";
import { cases as semanticCache } from "./semantic_cache.ts";
import { cases as wasiCli } from "./wasi_cli.ts";
import { cases as wasiHttp } from "./wasi_http.ts";
import { cases as wasmNativePackages } from "./wasm_native_packages.ts";
import { cases as directWasm } from "./direct_wasm.ts";
import { cases as wasmControl } from "./direct_wasm/control.ts";
import { cases as wasmMemory } from "./direct_wasm/memory.ts";
import { cases as wasmVector } from "./direct_wasm/vector.ts";
import { cases as wasmAtomic } from "./direct_wasm/atomic.ts";
import { cases as wasmNumeric } from "./direct_wasm/numeric.ts";
import { cases as wasm64 } from "./direct_wasm/wasm64.ts";
import { cases as wasmFreestanding } from "./wasm_freestanding.ts";
import { cases as wasmOptimize } from "./direct_wasm/optimize.ts";

export type Case = (context: Context) => void | Promise<void>;
export type Suite = Record<string, Case | { run: Case; timeoutMs?: number; unavailable?: () => string | undefined } | { referenceOnly: string }>;

const suites: Record<string, Suite> = {
    "generics::comptime": comptime,
    "generics::interfaces": genericInterfaces,
    "generics::reflection": reflection,
    "generics::specialize": specialize,
    "generics::types_and_cache": typesAndCache,
    closures,
    interfaces,
    interior,
    permissions,
    statics,
    async_tasks: asyncTasks,
    cancellation,
    cpu,
    scoped_tasks: scopedTasks,
    sync,
    "memory::buffers_allocators": buffersAllocators,
    "memory::jit_exec": jitExec,
    "memory::nested_leases": nestedLeases,
    "memory::raw_borrow": rawBorrow,
    "memory::raw_ops": rawOps,
    "memory::regions": regions,
    "memory::slices": slices,
    "memory::typed_ptr": typedPtr,
    "memory::typed_slices": typedSlices,
    host_io: hostIo,
    map,
    net,
    os_primitives: osPrimitives,
    text,
    fmt,
    formatting,
    init,
    panic_locations: panicLocations,
    running,
    source_tools: sourceTools,
    testing,
    build_cache: buildCache,
    build_steps: buildSteps,
    metrics,
    semantic_cache: semanticCache,
    wasi_cli: wasiCli,
    wasi_http: wasiHttp,
    wasm_native_packages: wasmNativePackages,
    direct_wasm: directWasm,
    "direct_wasm::control": wasmControl,
    "direct_wasm::memory": wasmMemory,
    "direct_wasm::vector": wasmVector,
    "direct_wasm::atomic": wasmAtomic,
    "direct_wasm::numeric": wasmNumeric,
    "direct_wasm::wasm64": wasm64,
    wasm_freestanding: wasmFreestanding,
    "direct_wasm::optimize": wasmOptimize,
};
const inventory = Object.entries(suites).flatMap(([suite, cases]) =>
    Object.entries(cases).map(([name, test]) => ({ suite, id: `suite::${suite}::${name}`, test })),
);
const suiteNames = new Set(Object.keys(suites).flatMap((suite) => [suite, suite.split("::")[0]]));

async function main(): Promise<number> {
    const { values } = parseArgs({
        options: {
            compiler: { type: "string" },
            list: { type: "boolean" },
            suite: { type: "string", multiple: true },
            case: { type: "string", multiple: true },
        },
    });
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
    for (const suite of requestedSuites) assert.ok(suiteNames.has(suite), `unknown suite ${suite}`);
    for (const id of requestedCases)
        assert.ok(
            inventory.some((entry) => entry.id === id),
            `unknown case ${id}`,
        );
    const selected = inventory.filter(
        ({ suite, id }) =>
            requestedSuites.length + requestedCases.length === 0 ||
            requestedSuites.some((name) => name === suite || suite.startsWith(`${name}::`)) ||
            requestedCases.includes(id),
    );
    assert.ok(selected.length, "selection contains no cases");

    const compiler = realpathSync(resolve(values.compiler));
    const artifactRoot = join(root, "artifacts/integration");
    mkdirSync(artifactRoot, { recursive: true });
    const evidence = mkdtempSync(join(artifactRoot, "run-"));
    console.log(`Integration logs ${evidence}`);
    const deadline = performance.now() + 1_200_000;
    const setupLog = join(evidence, "setup.log");
    const setup = testContext(compiler, evidence, deadline, setupLog);
    const probe = "tests/fixtures/minimal.zeo";
    const source = setup.zeo(["source", probe]);
    assert.ok(
        source.status === 0 && source.stdout === read(join(root, probe)) && !source.stderr,
        `expected a self-hosted Zeo compiler at ${compiler}\n${describe(source)}`,
    );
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
        if (typeof test !== "function" && "referenceOnly" in test) {
            unavailable++;
            if (requestedCases.includes(id)) explicitUnavailable++;
            console.log(`REFERENCE-ONLY ${id} (${test.referenceOnly})`);
            continue;
        }
        const reason = typeof test === "function" ? undefined : test.unavailable?.();
        if (reason) {
            unavailable++;
            if (requestedCases.includes(id)) explicitUnavailable++;
            console.log(`UNAVAILABLE ${id} (${reason})`);
            continue;
        }
        const run = typeof test === "function" ? test : test.run;
        const directory = mkdtempSync(join(tmpdir(), "zeo-integration-"));
        const log = join(evidence, `${id.split("::").slice(1).join("-")}.log`);
        const budget = typeof test === "function" ? undefined : test.timeoutMs;
        const caseDeadline = Math.min(start + (budget ?? 120_000), deadline);
        executed++;
        try {
            await run(integrationContext(compiler, directory, caseDeadline, log));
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
    console.log(
        `${passed}/${executed} passed, ${unavailable} unavailable, ${selected.length - executed - unavailable} unexecuted (${selected.length} selected)`,
    );
    return executed > 0 &&
        passed === executed &&
        explicitUnavailable === 0 &&
        executed + unavailable === selected.length &&
        performance.now() < deadline
        ? 0
        : 1;
}

try {
    process.exitCode = await main();
} catch (error) {
    console.error(error instanceof Error ? error.message : error);
    process.exitCode = 1;
}
