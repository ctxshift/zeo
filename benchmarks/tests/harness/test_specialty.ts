import assert from "node:assert/strict";
import { once } from "node:events";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { join } from "node:path";
import test from "node:test";
import { measureWithDeadline } from "../../src/interop/direct_wasm.ts";
import { command, digest } from "../../src/shared/harness.ts";
import { benchmarkRoot, fixtureRoot } from "../../src/shared/paths.ts";
import { httpProbe } from "../../src/shared/live_process.ts";
import { scratch } from "../../src/shared/specialty.ts";
import { writeFixture } from "../../src/build/zeo_test_scaling.ts";

test("specialty CLI validates each supplied value before acting on help", async () => {
    for (const [script, argv, diagnostic] of [
        ["interop/direct_wasm", ["--unknown"], /unknown option/],
        ["interop/direct_wasm", ["--samples=bad", "--samples=1"], /invalid integer/],
        ["interop/direct_wasm", ["--samples=bad", "--help"], /invalid integer/],
        ["interop/direct_wasm", ["--compiler="], /--compiler requires a nonempty value/],
        ["interop/direct_wasm", ["--output", ""], /--output requires a nonempty value/],
        ["interop/optimizer_quality", ["--goal=bad", "--goal=speed"], /--goal requires speed or size/],
        ["build/build_equivalence", ["run", "--cases", "bad", "--cases", "cold"], /--cases requires/],
        ["build/native_warm_curve", ["--samples=2", "--samples=3"], /--samples requires an integer/],
        ["build/zeo_test_scaling", ["--timeout=bad", "--timeout=1"], /--timeout must be positive and finite/],
    ] as const) {
        const args = [process.execPath, join(benchmarkRoot, "src", script + ".ts"), ...argv];
        const result = await command(args, 10);
        assert.equal(result.exit, 2, JSON.stringify({ args, ...result }));
        assert.match(result.stderr, diagnostic);
        assert.equal(result.stdout, "");
    }
    const help = await command([process.execPath, join(benchmarkRoot, "src/interop/direct_wasm.ts"), "--samples=1", "--help"], 10);
    assert.equal(help.exit, 0, help.stderr);
    assert.match(help.stdout, /Usage: node benchmarks\/src\/interop\/direct_wasm\.ts/);
});

// Module header, function type (i32 -> i32), one function, and a step export.
const wasmStep = [
    0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00,
    0x01, 0x06, 0x01, 0x60, 0x01, 0x7f, 0x01, 0x7f,
    0x03, 0x02, 0x01, 0x00,
    0x07, 0x08, 0x01, 0x04, 0x73, 0x74, 0x65, 0x70, 0x00, 0x00,
];

test("direct Wasm oracle terminates a worker executing a nonterminating export", { timeout: 7000 }, () =>
    scratch("test-direct-wasm-", async root => {
        const artifact = join(root, "step.wasm");
        // step(x) = x + 42, followed by a replacement with loop { br 0 }.
        writeFileSync(artifact, Buffer.from([...wasmStep, 0x0a, 0x09, 0x01, 0x07, 0x00, 0x20, 0x00, 0x41, 0x2a, 0x6a, 0x0b]));
        assert.ok(await measureWithDeadline(artifact, "scalar", 2000) > 0);
        writeFileSync(artifact, Buffer.from([...wasmStep, 0x0a, 0x0a, 0x01, 0x08, 0x00, 0x03, 0x40, 0x0c, 0x00, 0x0b, 0x00, 0x0b]));
        assert.ok(WebAssembly.validate(readFileSync(artifact)));
        await assert.rejects(measureWithDeadline(artifact, "scalar", 1000), /Wasm oracle timed out/);
        const controller = new AbortController();
        const measurement = measureWithDeadline(artifact, "scalar", 5000, controller.signal);
        const abort = setTimeout(() => controller.abort(new Error("operator interrupted benchmark")), 250);
        try {
            await assert.rejects(measurement, /operator interrupted benchmark/);
        } finally {
            clearTimeout(abort);
        }
    }));

test("HTTP probe rejects both same-length wrong bodies", async () => {
    const bodies = new Map([["/command", "bad"], ["/probe", "XXXXXXXXXX"], ["/valid", "ok\n"]]);
    const server = createServer((request, response) => {
        const body = bodies.get(request.url ?? "")!;
        response.writeHead(200, { "Content-Length": Buffer.byteLength(body) });
        response.write(body.slice(0, 1));
        response.end(body.slice(1));
    });
    try {
        await once(server.listen(0, "127.0.0.1"), "listening");
        const address = server.address();
        assert.ok(address && typeof address !== "string");
        await httpProbe(address.port, "/valid", Buffer.from("ok\n"));
        await assert.rejects(httpProbe(address.port, "/command", Buffer.from("ok\n")), /unexpected HTTP response body/);
        await assert.rejects(httpProbe(address.port, "/probe", Buffer.from("wasi-ready")), /unexpected HTTP response body/);
    } finally {
        await new Promise<void>((resolve, reject) => server.close(error => error ? reject(error) : resolve()));
    }
});

test("test scaling hashes and pins LF fixture bytes from a CRLF checkout", () => scratch("test-test-scaling-", async root => {
    const fixture = join(fixtureRoot, "test-runner");
    const input = join(root, "input");
    const workspace = join(root, "workspace");
    mkdirSync(input);
    for (const name of ["package.toml", "package.lock"]) {
        const source = readFileSync(join(fixture, name), "utf8").replaceAll("\r\n", "\n");
        writeFileSync(join(input, name), source.replaceAll("\n", "\r\n"));
    }
    const { hashes } = writeFixture(workspace, input);
    for (const name of ["package.toml", "package.lock"]) {
        assert.ok(readFileSync(join(input, name), "utf8").includes("\r\n"));
        assert.ok(!readFileSync(join(workspace, name), "utf8").includes("\r"));
        assert.equal(hashes[name], digest(join(workspace, name)));
    }
    const lock = join(workspace, "package.lock");
    const pinned = readFileSync(lock);
    // Model the lockfile serialization performed by zeo fetch.
    writeFileSync(lock, readFileSync(join(fixture, "package.lock"), "utf8").replaceAll("\r\n", "\n"));
    assert.deepEqual(readFileSync(lock), pinned);
}));

test("WASI budget rejects string rates on both sides of the ratio on both hosts", () => scratch("test-wasi-budget-", async root => {
    const profiles = ["iteration", "shipping"];
    const samples = profiles.flatMap(profile => Array.from({ length: 3 }, () =>
        ({ profile, artifacts: { zeo: { errors: 0 }, c: { errors: 0 } } })));
    const components = Object.fromEntries(profiles.map(profile => [profile, {
        zeo_cold_seconds: 1, zeo_unchanged_seconds: 0.1, zeo_edit_seconds: 1,
        zeo_bytes: 100_000, zeo_startup_seconds: 0.01, zeo_peak_kib: 10_000,
    }]));
    const baseline = { bytes: 100_000, startup_seconds: 0.1, peak_kib: 10_000, requests_per_second: 50_000 };
    const paths = Object.fromEntries(["command", "custom", "http"].map(name => [name, join(root, name + ".json")]));
    for (const [host, system] of [["windows", "Windows"], ["wsl", "Linux"]]) {
        const common = { host: system, notes: "fixture", compiler: { sha256: "fixture" }, world_version: "0.3.1", samples };
        for (const name of ["command", "custom"]) writeFileSync(paths[name], JSON.stringify({ ...common, summary: components }));
        const argv = [process.execPath, join(benchmarkRoot, "src/wasi/check_wasi_budget.ts"), "--host", host,
            "--command", paths.command, "--custom", paths.custom, "--http", paths.http];
        for (const invalid of [undefined, "zeo", "c"]) {
            const artifact = (name: string) => ({ ...baseline, requests_per_second: invalid === name ? "50000" : 50_000 });
            const summary = Object.fromEntries(profiles.map(profile => [profile, { zeo_build_seconds: 1, zeo: artifact("zeo"), c: artifact("c") }]));
            writeFileSync(paths.http, JSON.stringify({ ...common, summary }));
            const result = await command(argv, 10);
            assert.equal(result.exit, invalid ? 1 : 0, result.stdout + result.stderr);
            if (invalid) assert.match(result.stdout, /C ratio: missing or invalid request rate/);
            else assert.match(result.stdout, /PASS/);
        }
    }
}));
