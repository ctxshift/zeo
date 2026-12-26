import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test, { type TestContext } from "node:test";
import { fileURLToPath } from "node:url";
import { compileModule, instantiate, prepare, readRequest, run } from "./zeo_policy.ts";

const guest = process.env.ZEO_POLICY_GUEST ?? process.argv[2] ?? "build/assets-probe.wasm";

function fixture(t: TestContext) {
    const root = mkdtempSync(join(tmpdir(), "zeo-policy-"));
    t.after(() => rmSync(root, { recursive: true, force: true }));
    const assets = join(root, "assets");
    const manifest = join(root, "request.toml");
    const wasm = join(root, "guest.wasm");
    mkdirSync(assets);
    writeFileSync(join(assets, "asset"), "Zeo");
    writeFileSync(join(root, "outside"), "private");
    writeFileSync(manifest, 'assets = "optional"');
    return { root, assets, manifest, wasm };
}

const wasi = "wasi_snapshot_preview1";
const i32 = 0x7f;
const i64 = 0x7e;

function u32(value: number): number[] {
    const bytes = [];
    while (value >= 128) {
        bytes.push((value & 127) | 128);
        value >>>= 7;
    }
    return [...bytes, value];
}

function name(text: string): number[] {
    const bytes = new TextEncoder().encode(text);
    return [...u32(bytes.length), ...bytes];
}

function section(id: number, payload: number[]): number[] {
    return [id, ...u32(payload.length), ...payload];
}

function module(...sections: number[][]): Uint8Array {
    return Uint8Array.from([0, 0x61, 0x73, 0x6d, 1, 0, 0, 0, ...sections.flat()]);
}

function functionType(params: number[] = [], results: number[] = []): number[] {
    return [0x60, ...u32(params.length), ...params, ...u32(results.length), ...results];
}

function functionImport(namespace: string, field: string, type: number): number[] {
    return [...name(namespace), ...name(field), 0, ...u32(type)];
}

function exported(field: string, kind: number, index: number): number[] {
    return [...name(field), kind, ...u32(index)];
}

function functionBody(...instructions: number[]): number[] {
    return [...u32(instructions.length + 2), 0, ...instructions, 0x0b];
}

test("mixed_guest", t => {
    assert.ok(existsSync(guest), `guest Wasm not found at ${guest}; set ZEO_POLICY_GUEST to the built assets probe`);
    const { root, assets, manifest } = fixture(t);
    const { request, compiled } = prepare(guest, manifest);
    assert.equal(run(request, compiled, null, "read_asset"), -8);
    assert.equal(run(request, compiled, assets, "read_asset"), "Z".charCodeAt(0));
    for (const entry of ["request_write", "truncate_asset", "read_parent"]) {
        assert.equal(run(request, compiled, assets, entry), -76, entry);
    }
    assert.equal(readFileSync(join(assets, "asset"), "utf8"), "Zeo");
    const outside = join(root, "private");
    mkdirSync(outside);
    writeFileSync(join(outside, "asset"), "private");
    symlinkSync(outside, join(assets, "link"), process.platform === "win32" ? "junction" : "dir");
    assert.equal(run(request, compiled, assets, "read_link"), -76);
});

test("the policy test runner fails when the integration guest is missing", t => {
    const { wasm } = fixture(t);
    const result = spawnSync(process.execPath, ["--test", "--test-name-pattern", "^mixed_guest$", fileURLToPath(import.meta.url)], {
        // Start the child as an independent test runner.
        env: { ...process.env, NODE_TEST_CONTEXT: undefined, ZEO_POLICY_GUEST: wasm },
        encoding: "utf8",
    });
    if (result.error) throw result.error;
    const output = result.stdout + result.stderr;
    assert.equal(result.status, 1, output);
    assert.match(output, /guest Wasm not found at /);
});

test("required_before_guest_start", t => {
    const { assets, manifest, wasm } = fixture(t);
    writeFileSync(wasm, module(
        section(1, [1, ...functionType()]),
        section(3, [2, 0, 0]),
        section(7, [1, ...exported("_start", 0, 1)]),
        section(8, [0]),
        section(10, [2, ...functionBody(0x00), ...functionBody()]),
    ));
    writeFileSync(manifest, 'assets = "required"');
    const { request, compiled } = prepare(wasm, manifest);
    assert.throws(() => run(request, compiled, null), /missing required read-only assets grant/);
    assert.throws(() => run(request, compiled, assets), WebAssembly.RuntimeError);
});

test("preflight", t => {
    const { manifest, wasm } = fixture(t);
    for (const [namespace, field] of [["custom", "callback"], [wasi, "fd_read"]]) {
        writeFileSync(wasm, module(
            section(1, [1, ...functionType()]),
            section(2, [1, ...functionImport(namespace, field, 0)]),
        ));
        assert.throws(() => prepare(wasm, manifest), /unsupported import or signature/);
    }
    const badImports = [
        [...name(wasi), ...name("fd_close"), 2, 0, 1],
        functionImport(wasi, "path_open", 0),
    ];
    for (const entry of badImports) {
        writeFileSync(wasm, module(
            section(1, [1, ...functionType([i32], [i32])]),
            section(2, [1, ...entry]),
        ));
        assert.throws(() => prepare(wasm, manifest), /unsupported import or signature/);
    }
    for (const invalid of [
        "", 'assets = "optional"\nnetwork = true', 'assets = "invalid"',
        'assets = "required"\nassets = "required"', "assets = true", '[grants]\nassets = "required"',
        'assets = "optional"\r', 'assets = "optional" #\x7f',
    ]) {
        writeFileSync(manifest, invalid);
        assert.throws(() => prepare(wasm, manifest), /manifest/, JSON.stringify(invalid));
    }
    for (const valid of [
        'assets = "optional"', "# request\r\n'assets' = 'optional' # comment\r\n",
        '"asset\\u0073" = "\\u006fptional"', 'assets = """\nopt\\\n   ional"""',
    ]) {
        writeFileSync(manifest, valid);
        assert.equal(readRequest(manifest), "optional", JSON.stringify(valid));
    }
    for (const [id, prefix, max, resource] of [[4, [0x70], 10_000, "table"], [5, [], 1024, "memory"]] as const) {
        for (const descriptor of [
            [1, ...prefix, 0, ...u32(max + 1)],
            [1, ...prefix, 1, 1, ...u32(max + 1)],
            [2, ...prefix, 0, 1, ...prefix, 0, 1],
        ]) {
            writeFileSync(wasm, module(section(id, descriptor)));
            assert.throws(() => prepare(wasm, manifest), new RegExp(`Wasm ${resource}`));
        }
    }
    writeFileSync(wasm, module(
        section(1, [1, ...functionType([i32])]),
        section(3, [1, 0]),
        section(7, [1, ...exported("_start", 0, 0)]),
        section(10, [1, ...functionBody()]),
    ));
    const { request, compiled } = prepare(wasm, manifest);
    assert.throws(() => run(request, compiled, null), /entry must have type/);
});

test("runtime_linker_enforces_host_allowlist", t => {
    const { assets, wasm } = fixture(t);
    for (const [namespace, field] of [[wasi, "clock_time_get"], [wasi, "constructor"], ["__proto__", "fd_read"]]) {
        writeFileSync(wasm, module(
            section(1, [1, ...functionType([i32, i64, i32], [i32])]),
            section(2, [1, ...functionImport(namespace, field, 0)]),
        ));
        assert.throws(() => instantiate(compileModule(wasm), assets), new RegExp(`${namespace}|${field}`));
    }
});

test("instantiation caps growth of memories and tables without a declared maximum", t => {
    const { manifest, wasm } = fixture(t);
    writeFileSync(wasm, module(
        section(4, [1, 0x70, 0, 1]),
        section(5, [1, 0, 1]),
        section(7, [2, ...exported("table", 1, 0), ...exported("memory", 2, 0)]),
    ));
    const { compiled } = prepare(wasm, manifest);
    const { instance, close } = instantiate(compiled, null);
    try {
        const table = instance.exports.table as WebAssembly.Table;
        const memory = instance.exports.memory as WebAssembly.Memory;
        assert.equal(table.grow(9999), 1);
        assert.throws(() => table.grow(1), RangeError);
        assert.equal(memory.grow(1023), 1);
        assert.throws(() => memory.grow(1), RangeError);
    } finally {
        close();
    }
});

test("guest start can open an asset using an otherwise private memory", t => {
    const { assets, manifest, wasm } = fixture(t);
    const i32Const = 0x41;
    writeFileSync(wasm, module(
        section(1, [3, ...functionType([i32, i32, i32, i32, i32, i64, i64, i32, i32], [i32]),
            ...functionType(), ...functionType([], [i32])]),
        section(2, [1, ...functionImport(wasi, "path_open", 0)]),
        section(3, [2, 1, 2]),
        section(5, [1, 0, 1]),
        section(7, [1, ...exported("_start", 0, 2)]),
        section(8, [1]),
        section(10, [2,
            ...functionBody(i32Const, 8, i32Const, 3, i32Const, 1, i32Const, 0, i32Const, 5,
                i32Const, 0, 0x42, 2, 0x42, 0, i32Const, 0, i32Const, 12, 0x10, 0, 0x36, 2, 0),
            ...functionBody(i32Const, 8, 0x28, 2, 0),
        ]),
        section(11, [1, 0, i32Const, 0, 0x0b, 5, ...new TextEncoder().encode("asset")]),
    ));
    const { request, compiled } = prepare(wasm, manifest);
    assert.equal(run(request, compiled, null), 8);
    assert.equal(run(request, compiled, assets), 0);
});
