import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { appendFileSync, cpSync, existsSync, mkdirSync, mkdtempSync, rmSync, unlinkSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import type { TestContext } from "node:test";
import { evaluate, measureCorpus, measureWorkload } from "./acceptance.ts";
import { freeze, materialize, verify, workloads } from "./corpus.ts";
import type { Frozen } from "./corpus.ts";
import { generate } from "./generate.ts";
import type { Workload } from "./generate.ts";
import { build, command, readJson, root, sourceScale } from "./harness.ts";
import type { CommandResult } from "./harness.ts";
import { applyEdits, inventory, measure, measurementTools, summarize } from "./run.ts";
import type { MeasurementTools } from "./run.ts";
import { measure as measureRuntime, oracle, signed } from "./runtime.ts";
import { instructions } from "./vm.ts";

function scratch(t: TestContext): string {
    const target = join(root, "../target");
    mkdirSync(target, { recursive: true });
    const directory = mkdtempSync(join(target, "benchmark-runner-test-"));
    t.after(() => rmSync(directory, { recursive: true, force: true }));
    return directory;
}

function result(exit: number | null): CommandResult {
    return { exit, seconds: 0, stdout: "", stderr: "" };
}

const nativeOk: MeasurementTools["nativeObject"] = async () => [[], { exit: 0, commands: [] }];

test("a good aggregate does not hide an individual workload regression", () => {
    const frozen = {
        method: { build_samples: 3, runtime_samples: 5, private_edit_budget_seconds: 2, runtime_ratio_budget: 1.05 },
        workloads: { fast: { parameters: { variant: 0 }, weight: 0.5 }, slow: { parameters: { variant: 0 }, weight: 0.5 } },
    };
    const measured = (ratio: number) => ({
        cold: { iteration: {} },
        warm: Array.from({ length: 3 }, () => ({ scenario: "private", edit_to_launch_seconds: 1 })),
        runtime: ["iteration", "shipping"].flatMap(profile => Array.from({ length: 5 }, () => ({
            profile, variant: 0, observation: { runtime_seconds: profile === "iteration" ? ratio : 1 },
        }))),
    });
    const reports = { fast: measured(0.5), slow: measured(1.1) };
    const evaluation = evaluate(frozen, reports);
    assert.ok(evaluation.aggregate_runtime_ratio !== null && evaluation.aggregate_runtime_ratio < 1);
    assert.equal(evaluation.accepted, false);
    reports.slow.runtime.pop();
    assert.equal(evaluate(frozen, reports).aggregate_runtime_ratio, null);
});

test("failed baselines produce no warm or runtime samples", async t => {
    const directory = scratch(t), fixture = join(directory, "fixture");
    generate("parser", fixture, 1, 1);
    const compiler = join(directory, "compiler");
    writeFileSync(compiler, "identity");
    const parameters = { modules: 1, size: 1, rounds: 1, variant: 0 };
    const { method } = freeze(join(directory, "corpus"), compiler, { parser: parameters });
    const failedBuild = t.mock.fn<MeasurementTools["build"]>(async () => ({ ...result(null), timeout: true }));
    const work = join(directory, "work");
    const report = await measureWorkload(compiler, fixture, work, parameters, method, undefined, {
        ...measurementTools, nativeObject: nativeOk, build: failedBuild,
    });
    assert.equal(failedBuild.mock.callCount(), 3);
    assert.deepEqual(report.warm, []);
    assert.deepEqual(report.runtime, []);
    assert.ok(report.warm_unavailable);
    assert.deepEqual(readJson(join(work, "report.json")), report);
});

test("acceptance keeps an incomplete checkpoint after a failure in the last workload", async t => {
    const directory = scratch(t), sources = join(directory, "corpus"), compiler = join(directory, "compiler");
    writeFileSync(compiler, "identity");
    const frozen = freeze(sources, compiler, { parser: { modules: 1, size: 1, rounds: 1, variant: 0 } });
    frozen.method = { ...frozen.method, profiles: ["iteration", "shipping"], build_samples: 1, runtime_samples: 1 };
    const output = join(directory, "partial"), completed = join(directory, "completed");
    mkdirSync(output);
    mkdirSync(completed);
    let builds = 0;
    const tools: MeasurementTools = {
        nativeObject: nativeOk,
        async build(_compiler, _source, executable, cache) {
            if (++builds === 4) throw new Error("interrupted before the private edit sample completed");
            mkdirSync(cache, { recursive: true });
            writeFileSync(executable, "executable");
            return result(0);
        },
        async command(_args, _timeout, env) {
            return {
                ...result(42), origin_to_launch_seconds: 0.01,
                stdout: JSON.stringify({ checksum: Number(env?.ZEO_BENCH_EXPECTED), runtime_seconds: 1 }),
            };
        },
    };
    const header = { frozen };
    await assert.rejects(measureCorpus(compiler, sources, output, header, tools), /interrupted before the private edit/);
    type Checkpoint = { incomplete?: boolean; workloads: { parser: { warm: { scenario: string }[] } } };
    const partial = readJson<Checkpoint>(join(output, "report.json"));
    assert.equal(partial.incomplete, true);
    assert.deepEqual(partial.workloads.parser.warm.map(sample => sample.scenario), ["unchanged"]);

    const evaluation = await measureCorpus(compiler, sources, completed, header, tools);
    const complete = readJson<Checkpoint>(join(completed, "report.json"));
    assert.equal(evaluation.accepted, true);
    assert.equal(Object.hasOwn(complete, "incomplete"), false);
    assert.deepEqual(complete.workloads.parser.warm.map(sample => sample.scenario), ["unchanged", "private"]);
});

test("freeze verification rejects changed source and unexpected auxiliary inputs", t => {
    const directory = scratch(t), generated = join(directory, "corpus");
    const compiler = join(directory, "compiler");
    writeFileSync(compiler, "compiler identity");
    const frozen = freeze(generated, compiler, { parser: { modules: 1, size: 1, rounds: 1, variant: 0 } });
    verify(frozen, generated, compiler);
    const extra = join(generated, "parser/baseline.c");
    writeFileSync(extra, "int changed_input;\n");
    assert.throws(() => verify(frozen, generated, compiler), /auxiliary source changed/);
    unlinkSync(extra);
    appendFileSync(join(generated, "parser/part0/run.zeo"), "\n");
    assert.throws(() => verify(frozen, generated, compiler), /source changed/);
});

test("materialized archived corpus matches every checked-in source and auxiliary SHA-256", t => {
    const frozen = readJson<Frozen>(join(root, "corpus.json"));
    const actual = materialize(join(scratch(t), "corpus"), workloads, "archived");
    assert.deepEqual(actual, frozen.workloads);
});

test("VM oracle and program lengths agree with their independent expectations", () => {
    const program = instructions(1, 2);
    assert.equal(program.flat().length, 33);
    assert.equal(program.length, 20);
    assert.equal(oracle({ name: "vm", modules: 2, size: 1 }, 7, 1), (7 * 3 + 1) + ((7 + 1) * 5 + 8));
});

test("services oracle and rejected-edit diagnostics are preserved", () => {
    const spec = { name: "services", modules: 1, size: 1 };
    // Body error 8, ASCII response 186, release and shutdown 2, plus two one-step jobs.
    const expected = signed(8 + 186 + 2 + (7 * 1664525 + 1013904223) + (8 * 1664525 + 1013904223));
    assert.equal(oracle(spec, 7, 1), expected);
    const summary = summarize([{ profile: "iteration", scenario: "permission", expected_error: "thread-affine" }]);
    assert.equal(summary["iteration/permission"].diagnostics, 1);
    assert.equal(summary["iteration/permission"].median_seconds, null);
});

test("missing native helper compiler is recorded as a failure", async t => {
    const directory = scratch(t), fixture = join(directory, "fixture");
    generate("parser", fixture, 1, 1);
    const cc = process.env.CC;
    process.env.CC = "zeo-missing-native-compiler";
    try {
        const report = await measureRuntime("unused", fixture, join(directory, "output"), ["iteration"], 1, 1, 7, 1);
        assert.ok(report.profiles.iteration.failure);
        const records = await measure("unused", fixture, join(directory, "build"), ["iteration"], 1, 1, { cases: ["cold"] });
        assert.ok(records[0].failure);
    } finally {
        if (cc === undefined) delete process.env.CC;
        else process.env.CC = cc;
    }
});

test("parser fixture generation is deterministic and its oracle is independent", t => {
    const directory = scratch(t), first = join(directory, "first"), second = join(directory, "second");
    const spec = generate("parser", first, 2, 3);
    generate("parser", second, 2, 3);
    assert.deepEqual(sourceScale(first), sourceScale(second));
    assert.equal(oracle(spec, 7, 1), 143);
    assert.equal(oracle(spec, 7, 2), 288);
});

const binary = process.platform === "win32" ? "zeo.exe" : "zeo";
const debugCompiler = join(root, "../target/debug", binary);
test("compiler accepts current generated workloads and reports expected rejected edits", {
    skip: existsSync(debugCompiler) ? false : "build the local debug compiler to check generated Zeo",
}, t => {
    const directory = scratch(t);
    for (const name of Object.keys(workloads) as Workload[]) {
        const source = join(directory, name);
        const spec = generate(name, source, 2, 4);
        for (const scenario of ["cold", ...Object.keys(spec.edits)]) {
            const trial = join(directory, `${name}-${scenario}`);
            cpSync(source, trial, { recursive: true });
            applyEdits(trial, spec.baseline_edits?.[scenario] ?? []);
            applyEdits(trial, spec.edits[scenario] ?? []);
            const check = spawnSync(debugCompiler, ["check", trial], { encoding: "utf8" });
            assert.ifError(check.error);
            const expected = spec.expected_errors?.[scenario];
            if (expected) {
                assert.notEqual(check.status, 0, `${name}/${scenario}`);
                assert.ok(check.stderr.includes(expected), check.stderr);
            } else {
                assert.equal(check.status, 0, `${name}/${scenario}\n${check.stderr}`);
            }
        }
    }
});

test("container oracles distinguish dispatch from little-endian serialization", () => {
    const spec = { name: "containers", modules: 1, size: 1 };
    for (let variant = 0; variant < 4; variant++) assert.equal(oracle(spec, 7, 1, variant), 8);
    // Encoded 7 and 8 each have three trailing zero bytes. The slot returns both.
    assert.equal(oracle(spec, 7, 1, 4), (7 + 8) * 31 ** 3);
});

test("full workload oracles preserve signed checksums across many cycles", () => {
    // Independent reference checksums for the original workloads.
    const checksums = {
        parser: [1175836784, -1252616448], containers: [-1845031072, 97901568],
        services: [-1640677424, 1569679360], vm: [-1787208224, 1356721152],
    };
    for (const [name, [frozen, long]] of Object.entries(checksums)) {
        const parameters = workloads[name as Workload];
        assert.equal(oracle({ name, ...parameters }, 7, parameters.rounds, parameters.variant), frozen, name);
        assert.equal(oracle({ name, ...parameters }, 997, 100_000_000, parameters.variant), long, name);
    }
});

test("build runner selects the requested native variant", async t => {
    const directory = scratch(t), fixture = join(directory, "fixture");
    const spec = generate("containers", fixture, 1, 1);
    const execute = t.mock.fn<MeasurementTools["command"]>(async () => result(42));
    const records = await measure("unused", fixture, join(directory, "work"), ["iteration"], 1, 1, {
        cases: ["unchanged"], variant: 4, tools: {
            command: execute, nativeObject: nativeOk, build: async () => result(0),
        },
    });
    assert.equal(records[0].failure, undefined);
    const env = execute.mock.calls[0].arguments[2];
    assert.equal(env?.ZEO_BENCH_VARIANT, "4");
    assert.equal(env?.ZEO_BENCH_EXPECTED, String(oracle(spec, 7, 1, 4)));
});

test("build runner can disable compiler timing records", async t => {
    const execute = t.mock.fn<MeasurementTools["command"]>(async () => result(0));
    await build("compiler", "source", "image", "cache", "iteration", 1, [], false, execute);
    assert.ok(!execute.mock.calls[0].arguments[0].includes("--timings"));
});

test("build runner can prime with a distinct compiler", async t => {
    const directory = scratch(t), fixture = join(directory, "fixture");
    generate("parser", fixture, 1, 1);
    const measured = join(directory, "measured"), prime = join(directory, "prime");
    writeFileSync(measured, "measured");
    writeFileSync(prime, "prime");
    const compile = t.mock.fn<MeasurementTools["build"]>(async () => result(0));
    const records = await measure(measured, fixture, join(directory, "work"), ["iteration"], 1, 1, {
        cases: ["unchanged"], primeCompiler: prime, tools: {
            command: async () => result(42), nativeObject: nativeOk, build: compile,
        },
    });
    assert.equal(records[0].failure, undefined);
    assert.deepEqual(compile.mock.calls.map(call => call.arguments[0]), [prime, measured]);
});

test("launch failure is a record", async () => {
    const failed = await command(["zeo-benchmark-nonexistent-command"]);
    assert.equal(failed.exit, null);
    assert.ok(failed.launch_error);
});

test("synchronous spawn failure is a record", async () => {
    const failed = await command(["invalid\0executable"]);
    assert.equal(failed.exit, null);
    assert.match(failed.launch_error ?? "", /null bytes/);
    assert.equal(failed.stderr, failed.launch_error);
    assert.equal(failed.stdout, "");
    assert.ok(failed.seconds >= 0);
});

test("build CLI includes the compiler launch error in its report", t => {
    const directory = scratch(t), output = join(directory, "build");
    const compiler = join(directory, process.platform === "win32" ? "compiler.cmd" : "compiler");
    writeFileSync(compiler, "invalid compiler");
    const run = spawnSync(process.execPath, [
        join(root, "run.ts"), "--compiler", compiler, "--profiles", "debug", "--cases", "cold",
        "--samples", "1", "--output", output, "--notes", "launch failure",
    ], { encoding: "utf8" });
    assert.ifError(run.error);
    assert.equal(run.status, 1, run.stderr);
    const report = readJson<{ records: { build: CommandResult; failure: string }[] }>(join(output, "report.json"));
    assert.equal(report.records.length, 1);
    assert.equal(report.records[0].build.exit, null);
    assert.ok(report.records[0].build.launch_error);
    assert.equal(report.records[0].failure, "build failed or timed out");
});

test("invalid CLI arguments exit 2 before creating benchmark output", t => {
    const directory = scratch(t), output = join(directory, "output"), compiler = join(directory, "compiler");
    const manifest = join(directory, "manifest.json");
    const fixture = join(root, "fixtures/build");
    const cwd = directory;
    const base = ["--compiler", compiler, "--output", output, "--notes", "validation"];
    const frozen = ["--root", output, "--compiler", compiler, "--manifest", manifest];
    const cases: [string, string[]][] = [
        ...[
            ["--compiler="], ["--fixture", ""], ["--output", ""], ["--notes="], ["--prime-compiler="],
            ["--samples=0"], ["--timeout=-1"], ["--timings=no"], ["--unknown"], ["--cases", "missing"], ["--variant", "1"],
            ["--profiles", "debug", ""],
        ].map((invalid): [string, string[]] => ["run.ts", [...base, "--fixture", fixture, ...invalid]]),
        ["runtime.ts", [...base, "--fixture", fixture, "--timeout=-1"]],
        ["corpus.ts", [...frozen, "--root", ""]],
        ["corpus.ts", [...frozen, "--source-format="]],
        ["corpus.ts", [...frozen, "--verify", "--source-format=bogus"]],
        ["generate.ts", ["parser", "--output", output, "--source-format=bogus"]],
        ["acceptance.ts", [...base, "--root", fixture, "--manifest="]],
        ["paired_runtime.ts", ["--fixture", fixture, "--iteration", compiler, "--shipping", compiler,
            "--output", output, "--rounds", "0", "--notes", "validation"]],
        ["storage.ts", ["--compiler", compiler, "--output", output, "--fixture="]],
    ];
    for (const [script, args] of cases) {
        const run = spawnSync(process.execPath, [join(root, script), ...args], { cwd, encoding: "utf8" });
        assert.ifError(run.error);
        assert.equal(run.status, 2, `${script} ${JSON.stringify(args)}: ${run.stderr}`);
        assert.equal(existsSync(output), false, script);
        assert.equal(existsSync(manifest), false, script);
        assert.equal(existsSync(join(cwd, "report.json")), false, script);
    }
});

test("timeout kills the process tree and retains collected output", async () => {
    const childProgram = `
        const { spawn } = require("node:child_process");
        spawn(process.execPath, ["-e", "setTimeout(() => {}, 10_000)"], { stdio: "inherit" });
        console.log("descendant launched");
        setTimeout(() => {}, 10_000);
    `;
    const timedOut = await command([process.execPath, "-e", childProgram], 1);
    assert.equal(timedOut.exit, null);
    assert.equal(timedOut.timeout, true);
    assert.match(timedOut.stdout, /descendant launched/);
    assert.ok(timedOut.seconds < 8);
});

test("inventory records content changes and native objects", t => {
    const directory = scratch(t);
    for (const name of ["unit.c", "unit.obj", "unit.o"]) writeFileSync(join(directory, name), "before");
    const before = inventory(directory);
    writeFileSync(join(directory, "unit.c"), "after");
    const after = inventory(directory);
    assert.equal(Object.keys(before).length, 3);
    assert.notEqual(before["unit.c"], after["unit.c"]);
    assert.equal(before["unit.obj"], after["unit.obj"]);
});
