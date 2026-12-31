import assert from "node:assert/strict";
import { existsSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { setTimeout } from "node:timers/promises";
import test from "node:test";
import { capture, traceEnvironment, validBuild } from "../../src/build/build_trace.ts";
import { newDirectory } from "../../src/shared/harness.ts";

const cli = join(import.meta.dirname, "../../src/build/build_trace.ts");

function fixture() {
    const directory = mkdtempSync(join(tmpdir(), "zeo-trace-cli-"));
    writeFileSync(join(directory, "build"), `
const fs = require('node:fs');
const path = require('node:path');
const child = require('node:child_process');
const args = process.argv.slice(2);
const source = args[0];
const cache = args[args.indexOf('--cache-dir') + 1];
const output = args[args.indexOf('-o') + 1];
if (source === 'failure') { console.error('fixture build failed'); process.exit(7); }
if (source === 'stall') {
    const script = "setTimeout(() => require('node:fs').writeFileSync('descendant-alive', 'alive'), 2000)";
    const descendant = child.spawn(process.execPath, ['-e', script], { stdio: 'ignore' });
    console.error('descendant started', descendant.pid);
    setInterval(() => {}, 1000);
    return;
}
const warm = fs.existsSync(cache);
fs.mkdirSync(cache, { recursive: true });
fs.writeFileSync(path.join(cache, 'state'), 'primed');
fs.writeFileSync(output, 'fixture');
if (process.env.ZEO_BUILD_TRACE === '1') {
    if (process.env.ZEO_BUILD_TRACE_PROGRESS === '1') console.error('zeo build trace: started');
    const wall = warm ? 1 : 2;
    console.error(JSON.stringify({kind:'zeo.build.trace.v1',success:true,complete:true,critical_path_wall_ns:wall,phases:{other:{wall_ns:wall}}}));
}
`);
    return directory;
}

async function run(directory: string, output: string, args: string[], compiler = process.execPath) {
    const logs = join(directory, `${output}-logs`);
    newDirectory(logs);
    const result = await capture([process.execPath, cli, "--compiler", compiler, "--output", output, ...args], logs, 30,
        traceEnvironment(false, false, false), directory);
    return { result, report: JSON.parse(readFileSync(join(directory, output, "summary.json"), "utf8")) };
}

test("build trace CLI isolates states, alternates controls and records medians and progress", async () => {
    const directory = fixture();
    const { result, report } = await run(directory, "samples", ["--overhead", "--samples", "2", "--progress", "--", "fixture.zeo"]);
    assert.ok(validBuild(result), result.stderr);
    assert.deepEqual(report.runs.map(run => [run.mode, run.state]), [
        ["control", "cold"], ["control", "warm"], ["trace", "cold"], ["trace", "warm"],
        ["trace", "cold"], ["trace", "warm"], ["control", "cold"], ["control", "warm"],
    ]);
    const caches = report.runs.map(run => run.args[run.args.indexOf("--cache-dir") + 1]);
    assert.equal(new Set(caches).size, 4);
    for (let i = 0; i < caches.length; i += 2) assert.equal(caches[i], caches[i + 1]);
    for (const run of report.runs) {
        if (run.mode === "trace") {
            assert.equal(run.trace.critical_path_wall_ns, run.state === "warm" ? 1 : 2);
            assert.match(readFileSync(run.stderr, "utf8"), /trace: started/);
        } else {
            assert.equal(run.trace, null);
        }
        assert.ok(report.medians[run.state][run.mode] > 0);
    }
});

test("build trace can measure a separate trace-disabled parent compiler", async () => {
    const directory = fixture();
    const { result, report } = await run(directory, "parent", ["--baseline-compiler", process.execPath, "--", "fixture.zeo"]);
    assert.ok(validBuild(result), result.stderr);
    assert.ok(report.baseline_sha256);
    const runtime = report.options[report.options.indexOf("--runtime-root") + 1];
    assert.deepEqual(readFileSync(join(runtime, "runtime/integer.c")), readFileSync(join(runtime, "src/codegen/runtime/integer.c")));
    assert.deepEqual(report.runs.map(run => run.mode), ["control", "control", "trace", "trace", "baseline", "baseline"]);
    assert.equal(report.runs[4].trace, null);
    assert.equal(report.runs[5].trace, null);
    assert.ok(report.medians.warm.baseline > 0);
});

test("build trace retains failures and keeps invalid samples out of medians", async () => {
    const directory = fixture();
    const failure = await run(directory, "failure", ["--", "failure"]);
    assert.equal(failure.result.exit, 1);
    assert.equal(failure.report.runs[0].exit, 7);
    assert.equal(failure.report.medians.cold.trace, null);
    assert.match(readFileSync(failure.report.runs[0].stderr, "utf8"), /fixture build failed/);

    const invalidCompiler = join(directory, "invalid-compiler");
    writeFileSync(invalidCompiler, "invalid executable");
    const launch = await run(directory, "launch", ["--", "fixture.zeo"], invalidCompiler);
    assert.equal(launch.result.exit, 1);
    assert.ok(launch.report.runs[0].launchError);
    assert.equal(launch.report.medians.cold.trace, null);

    const syncLogs = join(directory, "sync-launch");
    newDirectory(syncLogs);
    const sync = await capture([process.execPath, "bad\0arg"], syncLogs, 1, process.env);
    assert.ok(sync.launchError);
    assert.match(readFileSync(sync.stderr, "utf8"), /null bytes|ERR_INVALID_ARG_VALUE/);
    assert.equal(validBuild({ ...sync, exit: 0, launchError: undefined, timedOut: true }), false);
});

test("build trace deadline retains partial logs and terminates descendants", async () => {
    const directory = fixture();
    const { result, report } = await run(directory, "stall", ["--timeout", "1", "--", "stall"]);
    assert.equal(result.exit, 1);
    assert.ok(report.runs[0].timedOut);
    assert.equal(report.medians.cold.trace, null);
    assert.match(readFileSync(report.runs[0].stderr, "utf8"), /descendant started \d+/);
    await setTimeout(2200);
    assert.equal(existsSync(join(directory, "descendant-alive")), false);
});
