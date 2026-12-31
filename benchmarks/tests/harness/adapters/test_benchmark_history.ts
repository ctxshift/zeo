import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import { once } from "node:events";
import fs from "node:fs";
import { homedir, tmpdir } from "node:os";
import { basename, dirname, join } from "node:path";
import { test } from "node:test";
import type { TestContext } from "node:test";
import { benchmarkRoot } from "../../../src/shared/paths.ts";
import {
    currentObservations, defaultHistory, environmentKey, loadHistory, main as historyMain, observations,
    record, relationshipKey, render,
} from "../../../../scripts/benchmarks/benchmark_history.ts";
import { digest, list, object, parseReport, sha256, string } from "../../../../scripts/benchmarks/report_data.ts";
import type { JsonObject } from "../../../../scripts/benchmarks/report_data.ts";
import { inputContext, runBenchmark } from "../../../../scripts/benchmarks/run_benchmark.ts";

const inputs = { fixture: { "fixture.json": "edits-one" }, harness: { "run.py": "timing-one" } };
const report = (seconds: number | null = 1) => ({
    environment: { compiler_sha256: "compiler-one", platform: "test" },
    scale: { sha256: { "main.zeo": "source-one" } }, method: "restarted build", compiler_timings: "on", variant: 0,
    records: [{ profile: "iteration", scenario: "private", sample: 0, edit_to_launch_seconds: seconds }],
});

function paths(t: TestContext) {
    const dir = fs.mkdtempSync(join(tmpdir(), "zeo-benchmark-test-"));
    t.after(() => fs.rmSync(dir, { recursive: true, force: true }));
    return { dir, history: join(dir, "history.jsonl"), source: join(dir, "report.json"), markdown: join(dir, "history.md") };
}

function write(path: string, value: unknown) {
    fs.writeFileSync(path, JSON.stringify(value));
}

function key(value: JsonObject, context: JsonObject | null = inputs) {
    return observations(value, context)[0].comparison_key;
}

test("imported reports use portable paths before hashing and leave the source intact", t => {
    const { dir, history, source } = paths(t);
    const raw = report();
    const data = { ...raw, environment: { ...raw.environment, compiler: join(homedir(), "tools", "zeo") },
        "C:\\Users\\Bob\\source\\zeo\\file": ["/home/bob/tools", "C:\\Program Files (x86)\\tool"] };
    write(source, data);
    record(source, { history });
    const [entry] = loadHistory(history);
    const archived = fs.readFileSync(join(dir, string(entry.report, "report path")));
    assert.equal(sha256(archived), entry.report_sha256);
    const portable = parseReport(archived.toString("utf8"));
    assert.match(string(object(portable.environment, "environment").compiler, "compiler"), /^<home>/);
    assert.deepEqual(portable["<repo>\\file"], ["<home>/tools", "<program-files-x86>\\tool"]);
    assert.deepEqual(JSON.parse(fs.readFileSync(source, "utf8")), data);
});

test("canonical identity preserves Python JSON key order, Unicode escapes, and numeric types", () => {
    const canonical = String.raw`{"10":1.0,"2":1,"label":"\u00e9","tiny":1e-05}`;
    const data = parseReport('{"tiny":0.00001,"2":1,"10":1.0,"label":"é"}');
    assert.equal(digest(data), sha256(canonical));
    assert.notEqual(digest(data), digest(parseReport(canonical.replace("1.0", "1"))));
});

for (const state of ["missing archive", "hash mismatch", "invalid JSON"]) {
    test(`archive lookup keeps observations in an unverified series for ${state}`, t => {
        const { dir, history, markdown } = paths(t);
        const expected = state === "invalid JSON" ? "corrupt archived report" : JSON.stringify(report());
        const hash = sha256(expected);
        const archive = `reports/${hash}.json`;
        if (state !== "missing archive") {
            fs.mkdirSync(join(dir, dirname(archive)));
            fs.writeFileSync(join(dir, archive), "corrupt archived report");
        }
        const samples = [{ seconds: 1, failure: null, pointer: "/records/0" },
            { seconds: null, failure: "timed out", pointer: "/records/1" }];
        const run = {
            schema: 1, recorded_utc: "2026-09-17T00:00:00+00:00", measured_utc: "2026-09-17T00:00:00+00:00",
            label: "historical", report: archive, report_sha256: hash, partial: false, compiler_revision: null,
            observations: [{ comparison_key: "verified-same-key", workload: "fixture", profile: "iteration",
                scenario: "private", metric: "edit_to_launch_seconds", samples }],
        };
        write(history, run);
        const before = fs.readFileSync(history);
        const [current] = currentObservations(run, history);
        assert.equal(current.prime_compiler_relationship, "unverified");
        assert.equal(current.comparison_key, relationshipKey("verified-same-key", "unverified"));
        assert.notEqual(current.comparison_key, relationshipKey("verified-same-key", "distinct"));
        assert.deepEqual(current.samples, samples);
        render(history);
        const rendered = fs.readFileSync(markdown, "utf8");
        const status = state === "missing archive" ? "" : ", invalid archive";
        assert.ok(rendered.includes(`historical (\`${hash.slice(0, 12)}\`${status})`));
        assert.ok(!rendered.includes(archive));
        assert.match(rendered, /1 \/ 2/);
        assert.deepEqual(fs.readFileSync(history), before);
    });
}

test("default history links valid legacy reports and prefers the canonical archive", t => {
    const { dir, history, source, markdown } = paths(t);
    write(source, { ...report(), prime_compiler: { sha256: "compiler-zero" } });
    record(source, { history });
    const [entry] = loadHistory(history);
    const path = string(entry.report, "archive path");
    assert.equal(defaultHistory, join(benchmarkRoot, "evidence", "history.jsonl"));
    const canonical = join(benchmarkRoot, "evidence", path);
    const legacy = join(benchmarkRoot, path);
    const canonicalFixture = join(dir, "canonical.json");
    const read = fs.readFileSync;
    t.mock.method(fs, "readFileSync", (file: fs.PathLike) => {
        if (file === defaultHistory) return read(history);
        if (file === canonical) return read(canonicalFixture);
        if (file === legacy) return read(join(dir, path));
        return read(file);
    });

    const [expected] = list(entry.observations, "observations");
    assert.deepEqual(currentObservations(entry, defaultHistory), [expected]);
    render(defaultHistory, markdown);
    assert.ok(read(markdown, "utf8").includes(`](../${path})`));

    fs.writeFileSync(canonicalFixture, "corrupt archived report");
    assert.equal(currentObservations(entry, defaultHistory)[0].prime_compiler_relationship, "unverified");
    render(defaultHistory, markdown);
    assert.match(read(markdown, "utf8"), /invalid archive/);

    fs.copyFileSync(join(dir, path), canonicalFixture);
    render(defaultHistory, markdown);
    assert.ok(read(markdown, "utf8").includes(`](${path})`));
});

test("Unix host identity keeps hardware and ignores free memory and metadata duration", () => {
    const original = { host: { cpu: { stdout: "cpu model", seconds: 1 }, ram: "MemTotal: 100\nMemFree: 50" } };
    const changed = structuredClone(original);
    changed.host.ram = "MemTotal: 100\nMemFree: 20";
    changed.host.cpu.seconds = 2;
    assert.deepEqual(environmentKey(original), environmentKey(changed));
    changed.host.cpu.stdout = "different cpu";
    assert.notDeepEqual(environmentKey(original), environmentKey(changed));
});

test("compiler revisions compare while source, inputs, and toolchain partition series", () => {
    const original = report();
    const changed = structuredClone(original);
    changed.environment.compiler_sha256 = "compiler-two";
    assert.equal(key(original), key(changed));
    assert.notEqual(key(original, null), key(changed, null));
    changed.scale.sha256["main.zeo"] = "different-source";
    assert.notEqual(key(original), key(changed));
    assert.notEqual(key(original), key({ ...original, environment: { ...original.environment,
        native_version: { stdout: "different compiler" } } }));
    assert.notEqual(key(original), key(original, { ...inputs, fixture: { "fixture.json": "different edit" } }));
});

test("prime compiler relationship partitions series across measured revisions", () => {
    const original = report();
    const same = { ...original, prime_compiler: { path: "compiler.exe", sha256: "compiler-one" } };
    const distinct = { ...same, prime_compiler: { path: "prime.exe", sha256: "compiler-zero" } };
    const later = { ...distinct, environment: { ...distinct.environment, compiler_sha256: "compiler-two" },
        prime_compiler: { path: "prime-two.exe", sha256: "compiler-three" } };
    assert.equal(key(original), key(same));
    assert.notEqual(key(same), key(distinct));
    assert.equal(key(distinct), key(later));
    assert.notEqual(key(distinct), key({ ...original, prime_compiler: { path: "prime.exe" } }));
});

test("build options partition series and default consistently for legacy reports", () => {
    const { compiler_timings, variant, ...legacy } = report();
    const original = { ...legacy, compiler_timings, variant };
    assert.equal(key(original), key(legacy));
    assert.notEqual(key(original), key({ ...original, compiler_timings: "off" }));
    assert.notEqual(key(original), key({ ...original, variant: 4 }));
    assert.notEqual(key(original), key(original, { ...inputs, input_schema: 2 }));
});

test("input context hashes fixture files, harnesses, and selected build options", t => {
    const { dir } = paths(t);
    const manifest = join(dir, "fixture.json");
    write(manifest, { name: "fixture" });
    fs.mkdirSync(join(dir, "nested"));
    fs.writeFileSync(join(dir, "nested", ".included"), "contents");
    const context = inputContext([`--fixture=${dir}`, "--variant", "4", "--timings", "off", "--timeout=123", "--notes", "bench"]);
    assert.equal(context.name, "fixture");
    assert.equal(context.variant, 4);
    assert.equal(context.compiler_timings, "off");
    assert.equal(context.timeout_seconds, 123);
    assert.deepEqual(context.fixture, { "fixture.json": sha256(fs.readFileSync(manifest)), "nested/.included": sha256("contents") });
    const harness = object(context.harness, "harness");
    for (const name of ["benchmarks/src/build/run.ts", "benchmarks/src/build/acceptance.ts", "benchmarks/src/interop/direct_wasm.ts"]) {
        assert.match(string(harness[name], "runner hash"), /^[0-9a-f]{64}$/);
    }
    fs.writeFileSync(join(dir, "nested", "README.md"), "fixture notes");
    fs.writeFileSync(join(dir, "nested", "run.log"), "debug output");
    write(join(dir, "report.json"), { output: true });
    assert.deepEqual(inputContext([`--fixture=${dir}`]).fixture, context.fixture);
});

test("record preserves regressions, failed samples, and immutable reports", t => {
    const { dir, history, source, markdown } = paths(t);
    write(source, report());
    assert.equal(record(source, { history, label: "baseline", context: inputs }), true);
    assert.equal(record(source, { history, label: "duplicate" }), false);
    const [original] = loadHistory(history);
    assert.equal(original.report, `reports/${original.report_sha256}.json`);
    const archive = join(dir, string(original.report, "report path"));
    const bytes = fs.readFileSync(archive);
    const worse = report(2);
    write(source, { ...worse, records: [...worse.records, { profile: "iteration", scenario: "private", failure: "timed out" }] });
    assert.equal(record(source, { history, label: "regression", context: inputs }), true);
    assert.deepEqual(fs.readFileSync(archive), bytes);
    const rows = loadHistory(history);
    assert.equal(rows.length, 2);
    assert.equal(rows[0].compiler_revision, null);
    assert.deepEqual(object(list(rows[1].observations, "observations")[0], "observation").samples, [
        { seconds: 2, failure: null, pointer: "/records/0" },
        { seconds: null, failure: "timed out", pointer: "/records/1" },
    ]);
    render(history);
    const rendered = fs.readFileSync(markdown, "utf8");
    assert.match(rendered, /\+100\.0%/);
    assert.match(rendered, /1 \/ 2/);
});

test("re-recording restores a missing archive and rejects a corrupt archive without changing the index", t => {
    const { dir, history, source } = paths(t);
    write(source, report());
    assert.equal(record(source, { history }), true);
    const before = fs.readFileSync(history);
    const [entry] = loadHistory(history);
    const archive = join(dir, string(entry.report, "archive path"));
    fs.unlinkSync(archive);
    assert.equal(record(source, { history }), false);
    assert.deepEqual(fs.readFileSync(archive), fs.readFileSync(source));
    fs.writeFileSync(archive, "corrupt archived report");
    assert.throws(() => record(source, { history }), /archived report content does not match its hash/);
    assert.equal(fs.readFileSync(archive, "utf8"), "corrupt archived report");
    assert.deepEqual(fs.readFileSync(history), before);
});

test("render reindexes archived reports without rewriting history", t => {
    const { history, source, markdown } = paths(t);
    for (const [seconds, hash] of [[1, "compiler-one"], [2, "compiler-zero"]]) {
        write(source, { ...report(Number(seconds)), prime_compiler: { path: "compiler.exe", sha256: hash } });
        record(source, { history, context: inputs });
    }
    const legacy = loadHistory(history).map(row => {
        const observation = object(list(row.observations, "observations")[0], "observation");
        delete observation.prime_compiler_relationship;
        observation.comparison_key = "legacy-stale-key";
        return JSON.stringify(row) + "\n";
    }).join("");
    fs.writeFileSync(history, legacy);
    render(history);
    assert.equal(fs.readFileSync(history, "utf8"), legacy);
    assert.equal(fs.readFileSync(markdown, "utf8").match(/^## build fixture/gm)?.length, 2);
});

test("render keeps Python's rounding on exact decimal midpoints", t => {
    const { history, source, markdown } = paths(t);
    write(source, report(0.03125));
    record(source, { history });
    render(history);
    assert.match(fs.readFileSync(markdown, "utf8"), /0\.0312 \| 0\.0312–0\.0312/);
});

test("writer death releases the lock and failed publication preserves history", { timeout: 10_000 }, async t => {
    const { history, source } = paths(t);
    write(source, report());
    const script = `import { writeSync } from "node:fs";
        import { locked } from ${JSON.stringify(new URL("../../../../scripts/benchmarks/benchmark_history.ts", import.meta.url).href)};
        locked(process.argv[1], () => {
            writeSync(1, "locked\\n");
            Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, 15_000);
        });`;
    const child = spawn(process.execPath, ["--input-type=module", "-e", script, history], { stdio: ["pipe", "pipe", "inherit"] });
    const closed = once(child, "close");
    try {
        await Promise.race([
            once(child.stdout, "data").then(([data]) => assert.equal(String(data).trim(), "locked")),
            closed.then(([code]) => assert.fail(`lock holder exited before reporting readiness (${code})`)),
        ]);
        assert.throws(() => record(source, { history }), /is locked/);
    } finally {
        child.kill();
        await closed;
    }
    assert.equal(record(source, { history }), true);
    const before = fs.readFileSync(history);
    write(source, report(2));
    const originalRename = fs.renameSync;
    const interrupted = t.mock.method(fs, "renameSync", (from: fs.PathLike, to: fs.PathLike) => {
        if (to === history) throw new Error("interrupted history publication");
        originalRename(from, to);
    });
    assert.throws(() => record(source, { history }), /interrupted history publication/);
    interrupted.mock.restore();
    assert.deepEqual(fs.readFileSync(history), before);
    assert.equal(record(source, { history }), true);
    assert.equal(loadHistory(history).length, 2);
});

test("invalid timings never append", t => {
    const { history, source } = paths(t);
    write(source, report(-1));
    assert.throws(() => record(source, { history }), /invalid timing at \/records\/0/);
    assert.equal(fs.existsSync(history), false);
});

test("incomplete acceptance reports require an explicit partial label", t => {
    const { history, source } = paths(t);
    write(source, { frozen: { workloads: { missing: {} } }, workloads: {} });
    assert.throws(() => record(source, { history }), /--partial/);
    assert.equal(fs.existsSync(history), false);
    assert.equal(historyMain([`--history=${history}`, "record", source, "--partial", "--compiler-revision", "abcdef"]), 0);
    const [entry] = loadHistory(history);
    assert.equal(entry.partial, true);
    assert.equal(entry.compiler_revision, "abcdef");
});

test("acceptance keeps timeout, diagnostic, and runtime observations", () => {
    const data = { frozen: { workloads: { parser: {
        scale: { sha256: {} }, auxiliary_sha256: {}, fixture_sha256: "fixture", parameters: { size: 10 },
    } }, input_sha256: { "run.py": "harness" }, method: { runtime_checks: "on", seed: 7,
        build_timeout_seconds: 120, runtime_timeout_seconds: 60 } }, workloads: { parser: {
        cold: { debug: { build: { exit: null, seconds: 120 }, failure: "timeout" } },
        warm: [{ profile: "iteration", scenario: "invalid", expected_error: "E1234", diagnostic_seconds: 0.1 }],
        runtime: [{ profile: "iteration", variant: 0, rounds: 100, observation: { runtime_seconds: 2 }, failure: "bad oracle" }],
    } } };
    const rows = observations(data);
    assert.deepEqual(rows.map(row => row.metric), ["compiler_seconds", "diagnostic_seconds", "runtime_seconds"]);
    assert.deepEqual(rows.map(row => row.samples[0].failure), ["timeout", null, "bad oracle"]);
    const changed = structuredClone(data);
    changed.frozen.method.runtime_checks = "off";
    assert.notEqual(rows[0].comparison_key, key(changed));
    assert.notEqual(rows[0].comparison_key, key({ ...data, frozen: { ...data.frozen, input_schema: 2 } }));
});

test("wrapper archives new failed reports and propagates the harness status", async t => {
    const { dir, history, markdown } = paths(t);
    const output = join(dir, "measurement");
    const args = ["--output", output];
    assert.equal(await runBenchmark(args, { history, launch: async (script, actual) => {
        assert.equal(basename(script), "run.ts");
        assert.deepEqual(actual, args);
        const data = report(null);
        fs.mkdirSync(output);
        write(join(output, "report.json"), { ...data, records: [{ ...data.records[0], failure: "build timed out" }] });
        return 1;
    } }), 1);
    const [entry] = loadHistory(history);
    const revision = spawnSync("git", ["rev-parse", "HEAD"], { encoding: "utf8" });
    if (revision.error) throw revision.error;
    assert.equal(entry.checkout_revision, revision.status === 0 ? revision.stdout.trim() : null);
    assert.equal(entry.compiler_revision, null);
    assert.deepEqual(object(list(entry.observations, "observations")[0], "observation").samples,
        [{ failure: "build timed out", pointer: "/records/0", seconds: null }]);
    assert.match(fs.readFileSync(markdown, "utf8"), /unavailable/);
    const before = fs.readFileSync(history);
    assert.equal(await runBenchmark([`--output=${output}`], { history, launch: async () => 1 }), 1);
    assert.deepEqual(fs.readFileSync(history), before);
});

test("wrapper preserves acceptance checkpoints after interruption", async t => {
    const { dir, history, source } = paths(t);
    assert.equal(await runBenchmark(["--acceptance", "--output", dir], { history, launch: async script => {
        assert.equal(basename(script), "acceptance.ts");
        write(source, { frozen: { workloads: { pending: {} } }, workloads: {} });
        return 130;
    } }), 130);
    assert.equal(loadHistory(history)[0].partial, true);
});

test("wrapper marks a failed final-workload checkpoint as partial and a completed run as complete", async t => {
    const { dir, history } = paths(t);
    const data = {
        frozen: {
            workloads: { parser: { scale: { sha256: {} }, auxiliary_sha256: {}, fixture_sha256: "fixture", parameters: {} } },
            input_sha256: { "run.ts": "harness" },
            method: { runtime_checks: "on", seed: 7, build_timeout_seconds: 120, runtime_timeout_seconds: 60 },
        },
        workloads: { parser: { warm: [{ profile: "iteration", scenario: "unchanged", edit_to_launch_seconds: 0.1 }] } },
    };
    for (const incomplete of [true, false]) {
        const output = join(dir, incomplete ? "checkpoint" : "completed");
        assert.equal(await runBenchmark(["--acceptance", "--output", output], { history, launch: async () => {
            fs.mkdirSync(output);
            write(join(output, "report.json"), incomplete ? { ...data, incomplete } : data);
            return 1;
        } }), 1);
    }
    const entries = loadHistory(history);
    assert.deepEqual(entries.map(entry => entry.partial), [true, false]);
    const [checkpoint] = list(entries[0].observations, "checkpoint observations");
    assert.deepEqual(object(checkpoint, "warm checkpoint").samples, [
        { failure: null, pointer: "/workloads/parser/warm/0", seconds: 0.1 },
    ]);
});

test("wrapper retains the report when fixture inputs disappear", async t => {
    const { dir, history, source } = paths(t);
    const fixture = join(dir, "fixture");
    fs.mkdirSync(fixture);
    write(join(fixture, "fixture.json"), { name: "fixture" });
    assert.equal(await runBenchmark(["--output", dir, "--fixture", fixture], { history, launch: async () => {
        write(source, report());
        fs.unlinkSync(join(fixture, "fixture.json"));
        return 0;
    } }), 0);
    assert.equal(loadHistory(history)[0].input_context, null);
});

test("wrapper preserves runner usage errors when history inputs are invalid", async t => {
    const { dir, history } = paths(t);
    const output = join(dir, "unused");
    const launch = async (script: string, args: string[]) => {
        const run = spawnSync(process.execPath, [script, ...args], { encoding: "utf8" });
        assert.ifError(run.error);
        assert.equal(run.status, 2, run.stderr);
        return run.status;
    };
    assert.equal(await runBenchmark(["--output"], { history, launch }), 2);
    assert.equal(await runBenchmark(["--output", output, "--timings=no"], { history, launch }), 2);
    assert.equal(fs.existsSync(output), false);
    assert.equal(fs.existsSync(history), false);
});

test("specialty options pass through to the selected external harness", async t => {
    const { history } = paths(t);
    for (const name of ["direct-wasm", "cpp-interop", "game-loop", "wasi-http-service", "wasi-custom", "wasi-command"]) {
        const args = ["--compiler", "zeo", `--${name}`, "--help"];
        assert.equal(await runBenchmark(args, { history, launch: async (script, forwarded) => {
            assert.equal(basename(script), name.replaceAll("-", "_") + ".ts");
            assert.deepEqual(forwarded, ["--compiler", "zeo", "--help"]);
            const help = spawnSync(process.execPath, [script, ...forwarded], { encoding: "utf8" });
            assert.ifError(help.error);
            assert.equal(help.status, 0, help.stderr);
            assert.match(help.stdout, /Usage: node benchmarks\/src\//);
            return 7;
        } }), 7);
        assert.equal(args[2], `--${name}`);
    }
    assert.equal(fs.existsSync(history), false);
});
