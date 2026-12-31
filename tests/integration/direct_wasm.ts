import assert from "node:assert/strict";
import { coreModule, memoryExport, wasmFunction, wasmEqual, invoke, wasmResult } from "./core-wasm.ts";
import { buildCore, checkExports, instantiateCore, type Workspace } from "./wasm-support.ts";
import { copyFileSync, existsSync, mkdirSync, readFileSync, symlinkSync, unlinkSync } from "node:fs";
import { basename, dirname, join } from "node:path";
import { describe, read, reject, root, succeed, type Context } from "./support.ts";
import type { Suite } from "./run.ts";

const SCALAR = read(join(root, "tests/fixtures/direct_wasm_scalar.zeo"));
const SCAN = read(join(root, "tests/fixtures/direct_wasm_scan.zeo"));

function scalar(context: Context, workspace: Workspace, backend: string): void {
    const [module, instance] = instantiateCore(context, workspace, SCALAR, backend, true);
    assert.deepEqual(WebAssembly.Module.imports(module), [
        { module: "env", name: "host_step", kind: "function" },
    ]);
    memoryExport(instance, "memory");
    checkExports(module, backend, "step");
    const step = wasmFunction(instance, "step", ["i32"], ["i32"]);
    assert.equal(step(0), 42);
    assert.equal(step(-1), -43);
}

function checkScan(context: Context, backend: string, checks: boolean): void {
    const workspace = context.workspace();
    const [module, instance] = instantiateCore(context, workspace, SCAN, backend, checks);
    assert.deepEqual(WebAssembly.Module.imports(module), []);
    checkExports(module, backend, "search");
    const search = wasmFunction(instance, "search", ["u32", "u32", "u32"], ["u32"]);
    const bytes = [97, 0, 128, 97, 98, 97];
    for (let start = 0; start <= bytes.length; start++) {
        for (let length = 0; length <= bytes.length - start; length++) {
            for (const [key, needle] of [97, 0, 128, 98, 122].entries()) {
                const expected = bytes.slice(start, start + length).indexOf(needle) >>> 0;
                assert.equal(
                    search(start, length, key),
                    expected,
                    `${backend}, ${checks}, ${start}, ${length}, ${key}`,
                );
            }
        }
    }
    if (checks) assert.throws(() => search(0, 6, 5), WebAssembly.RuntimeError);
    for (const args of [
        [6, 1, 0],
        [0xffffffff, 2, 0],
        [0, 0xffffffff, 0],
    ]) {
        assert.throws(() => search(...args), WebAssembly.RuntimeError);
    }
}

function mixedResult(ws: Workspace): number | bigint | undefined {
    const module = coreModule(ws.path("build/app.wasm"));
    assert.deepEqual(WebAssembly.Module.imports(module), []);
    return wasmFunction(new WebAssembly.Instance(module), "result", [], ["i32"])();
}

export const cases: Suite = {
    direct_wasm_scalar_needs_no_sdk(context) {
        const workspace = context.workspace();
        scalar(context, workspace, "direct-wasm");
        const tail = buildCore(
            context,
            workspace,
            "export C fn spin(x: i32) -> i32 { tail return spin(x); }",
            "direct-wasm",
            true,
        );
        reject(tail);
        assert.ok(tail.stderr.includes("direct-wasm"));
        const bytes = readFileSync(workspace.path("output.wasm"));
        const rejected = buildCore(
            context,
            workspace,
            "fn wide(x: u128) -> u128 { return x; } export C fn unsupported_wide() -> bool { return wide(1) == 1; }",
            "direct-wasm",
            true,
        );
        reject(rejected);
        assert.ok(rejected.stderr.includes("direct-wasm"));
        wasmEqual(readFileSync(workspace.path("output.wasm")), bytes);
    },
    direct_wasm_rejects_explicit_tail_return_with_a_local_borrow(context) {
        const workspace = context.workspace();
        const source = `
        fn read(value: &i32) -> i32 { return *value; }
        export C fn run(value: i32) -> i32 {
            const local = value + 2;
            tail return read(&local);
        }
    `;
        const ordinary = source.replaceAll("tail return", "return");
        const [, instance] = instantiateCore(context, workspace, ordinary, "direct-wasm", true);
        const run = wasmFunction(instance, "run", ["i32"], ["i32"]);
        wasmEqual(wasmResult(invoke(run, 40)), 42);
        for (let _iteration = 0; _iteration < 2; _iteration++) {
            const output = buildCore(context, workspace, source, "direct-wasm", true);
            reject(output);
            const stderr = output.stderr;
            assert.ok(stderr.includes("direct-wasm does not support this statement or cleanup"), `${stderr}`);
            assert.ok(stderr.includes("[E9000]"), `${stderr}`);
        }
    },
    direct_wasm_integer_boundaries_and_tagged_words(context) {
        const source = `
        use intrinsic;
        export C fn tag(value: i64) -> usize {
            return intrinsic.num.wrapping_shl(intrinsic.num.truncate(usize, value), 4) | 3;
        }
        export C fn untag(term: usize) -> i64 {
            return intrinsic.num.assert_exact(i64, intrinsic.num.truncate(isize, term) >> 4);
        }
        export C fn narrow(value: i64) -> u8 { return intrinsic.num.assert_exact(u8, value); }
        export C fn product(a: i64, b: i64) -> i64 { return a * b; }
        export C fn narrow_sum(a: u8, b: u8) -> u8 { return a + b; }
        export C fn delta(a: i64, b: i64) -> i64 { return a - b; }
        export C fn shifted(a: i16, n: u32) -> i16 {
            return intrinsic.num.wrapping_shl(a, n);
        }
    `;
        const ws = context.workspace();
        for (const checks of [true, false]) {
            const [, instance] = instantiateCore(context, ws, source, "direct-wasm", checks);
            const tag = wasmFunction(instance, "tag", ["i64"], ["i32"]);
            const untag = wasmFunction(instance, "untag", ["i32"], ["i64"]);
            for (const value of [-134_217_728, -42, 0, 42, 134_217_727]) {
                const tagged = Number(tag(value));
                wasmEqual(tagged & 15, 3);
                wasmEqual(wasmResult(invoke(untag, tagged)), value);
            }
            const narrow = wasmFunction(instance, "narrow", ["i64"], ["i32"]);
            wasmEqual(wasmResult(invoke(narrow, 255)), 255);
            assert.ok(invoke(narrow, -1).trap !== undefined);
            assert.ok(invoke(narrow, 256).trap !== undefined);
            const product = wasmFunction(instance, "product", ["i64", "i64"], ["i64"]);
            wasmEqual(wasmResult(invoke(product, -(1n << 63n), 1)), -(1n << 63n));
            wasmEqual(wasmResult(invoke(product, -(1n << 63n), 0)), 0);
            const narrow_sum = wasmFunction(instance, "narrow_sum", ["i32", "i32"], ["i32"]);
            const delta = wasmFunction(instance, "delta", ["i64", "i64"], ["i64"]);
            const shifted = wasmFunction(instance, "shifted", ["i32", "i32"], ["i32"]);
            wasmEqual(wasmResult(invoke(shifted, 0x4000, 1)), -32768);
            assert.ok(invoke(shifted, 1, 16).trap !== undefined);
            wasmEqual(wasmResult(invoke(delta, 0, (1n << 63n) - 1n)), -((1n << 63n) - 1n));
            if (checks) {
                assert.ok(invoke(delta, 0, -(1n << 63n)).trap !== undefined);
                assert.ok(invoke(product, -(1n << 63n), -1).trap !== undefined);
                assert.ok(invoke(narrow_sum, 255, 1).trap !== undefined);
            } else {
                wasmEqual(wasmResult(invoke(delta, 0, -(1n << 63n))), -(1n << 63n));
                wasmEqual(wasmResult(invoke(product, -(1n << 63n), -1)), -(1n << 63n));
                wasmEqual(wasmResult(invoke(narrow_sum, 255, 1)), 0);
            }
        }
    },
    default_wasm_backend_matches_scalar_contract(context) {
        scalar(context, context.workspace(), "c");
    },
    direct_wasm_borrowed_scan_needs_no_sdk(context) {
        checkScan(context, "direct-wasm", true);
        checkScan(context, "direct-wasm", false);
    },
    default_wasm_backend_matches_scan_contract(context) {
        checkScan(context, "c", true);
        checkScan(context, "c", false);
    },
    direct_wasm_rejects_other_targets_and_native_link_inputs(context) {
        const ws = context.workspace();
        ws.write("lib.zeo", SCALAR);
        ws.write("foreign.o", "unused");
        for (const [platform, options, expected] of [
            ["host", [], "freestanding shared-library"],
            ["wasm32-freestanding", ["--link-input", "foreign.o"], "link inputs"],
        ] as const) {
            const result = context.zeo(
                [
                    "build",
                    "lib.zeo",
                    "-o",
                    "lib.wasm",
                    "--kind",
                    "shared-library",
                    "--platform",
                    platform,
                    "--backend",
                    "direct-wasm",
                    ...options,
                ],
                { cwd: ws.directory },
            );
            reject(result);
            assert.ok(result.stderr.includes(expected), `${result.stderr}`);
            assert.ok(!existsSync(ws.path("lib.wasm")));
        }
    },
    direct_wasm_relinks_cached_c_and_cpp_without_clang(context) {
        const ws = context.workspace();
        const doctor = context.zeo(["doctor", "wasm"]);
        succeed(doctor);
        const receiptPath = /^ {2}receipt: (.+)$/m.exec(doctor.stdout)?.[1].trim();
        assert.ok(receiptPath, describe(doctor));
        const receipt = JSON.parse(read(receiptPath));
        const compiler = context.wasmTool("sdk");
        const privateBin = ws.path("sdk/bin");
        mkdirSync(privateBin, { recursive: true });
        const sdkRoot = dirname(dirname(compiler));
        const directoryLink = process.platform === "win32" ? "junction" : "dir";
        symlinkSync(join(sdkRoot, "lib"), ws.path("sdk/lib"), directoryLink);
        symlinkSync(join(sdkRoot, "share"), ws.path("sdk/share"), directoryLink);
        copyFileSync(join(sdkRoot, "VERSION"), ws.path("sdk/VERSION"));
        const privateCompiler = join(privateBin, basename(compiler));
        const linker = process.platform === "win32" ? "wasm-ld.exe" : "wasm-ld";
        copyFileSync(compiler, privateCompiler);
        copyFileSync(join(dirname(compiler), linker), join(privateBin, linker));
        const componentLinker = join(privateBin, basename(receipt.linker.path));
        copyFileSync(receipt.linker.path, componentLinker);
        receipt.linker.path = componentLinker;
        receipt.sdk.path = privateCompiler;
        ws.write("sdk/selection.json", JSON.stringify(receipt));
        ws.write(
            "package.toml",
            `manifest-version = 1
wasi-sources = ['src/shim.c', 'src/value.cpp']
[package]
name = 'mixed'
version = '0.1.0'
source-root = 'src'
[targets.app]
kind = 'shared-library'
platform = 'wasm32-freestanding'
root-module = 'app'
`,
        );
        ws.write("src/shim.c", "extern int value(int);\nint shim(int n) { return value(n); }\n");
        ws.write(
            "src/value.cpp",
            '#include "outer.h"\ntemplate<int N> int plus(int n) { return n + N; }\nextern "C" int value(int n) { return plus<OFFSET>(n); }\n',
        );
        ws.write("src/outer.h", '#include "inner $offset.h"\n');
        ws.write("src/inner $offset.h", "#define OFFSET 7\n");
        const zeo = (arg: number) =>
            ws.write(
                "src/app/main.zeo",
                `extern C fn shim(x: i32) -> i32;
fn run(arg: i32) -> i32 { unsafe { return shim(arg); } }
export C fn result() -> i32 { return run(${arg}); }
`,
            );
        const build = () =>
            context.zeo(["build", "--backend", "direct-wasm", "--explain", "-o", "build/app.wasm"], {
                cwd: ws.directory,
                env: { ZEO_WASM_TOOLCHAIN_DIR: ws.path("sdk") },
            });
        zeo(1);
        succeed(build());
        assert.equal(mixedResult(ws), 8);
        unlinkSync(privateCompiler);
        zeo(2);
        succeed(build());
        assert.equal(mixedResult(ws), 9);
        ws.write("src/inner $offset.h", "#define OFFSET 10\n");
        const changedWithoutClang = build();
        reject(changedWithoutClang);
        assert.match(
            changedWithoutClang.stderr,
            /clang|WASI tool or sysroot identity differs/i,
            describe(changedWithoutClang),
        );
        assert.equal(mixedResult(ws), 9);
        copyFileSync(compiler, privateCompiler);
        const rebuilt = build();
        succeed(rebuilt);
        assert.match(rebuilt.stderr, /shim\.c: reused/);
        assert.match(rebuilt.stderr, /value\.cpp: compiled/);
        assert.equal(mixedResult(ws), 12);

        ws.write(
            "src/app/main.zeo",
            `extern C fn shim(x: i32) -> i32;
export C fn result() -> i32 {
    unsafe {
        if intrinsic.mem.raw_is_null(intrinsic.mem.raw_slice(b"")) { return 0; }
        return shim(2);
    }
}`,
        );
        succeed(build());
        assert.equal(mixedResult(ws), 12);
        ws.write(
            "src/app/main.zeo",
            "extern C fn shim() -> i32;\nexport C fn result() -> i32 { unsafe { return shim(); } }",
        );
        const incompatible = build();
        reject(incompatible);
        assert.match(incompatible.stderr, /signature mismatch/, describe(incompatible));
        assert.equal(mixedResult(ws), 12);

        ws.write(
            "src/app/main.zeo",
            String.raw`use intrinsic;
extern C fn shim(x: i32) -> i32;
struct Cell { value: i32, }
static mut SEED: i32 = 4;
export C fn result() -> i32 {
    const cell = Cell { value: 5 };
    var heap = intrinsic.mem.heap();
    defer intrinsic.mem.end(move heap);
    var buffer = intrinsic.mem.allocate_heap_or_panic(&heap, 8, 27);
    defer intrinsic.mem.release(move buffer);
    const first = b"ab";
    const second = b"\x80\x00z";
    const contents = intrinsic.mem.slice(&buffer);
    if contents[7] == 27 && first[1] == b'b' {
        if second[2] == b'z' {
            unsafe { SEED += 1; return shim(SEED + cell.value); }
        }
    }
    return 0;
}`,
        );
        succeed(build());
        assert.equal(mixedResult(ws), 20);

        ws.write(
            "src/app/main.zeo",
            "extern C fn shim(x: i32) -> i32; extern C fn clock() -> i32; export C fn result() -> i32 { unsafe { return shim(clock()); } }",
        );
        succeed(build());
        const output = ws.path("build/app.wasm");
        const bytes = readFileSync(output);
        const module = coreModule(output);
        assert.deepEqual(WebAssembly.Module.imports(module), [
            { module: "env", name: "clock", kind: "function" },
        ]);
        const instance = new WebAssembly.Instance(module, { env: { clock: () => 32 } });
        assert.equal(wasmFunction(instance, "result", [], ["i32"])(), 42);
        ws.write(
            "src/shim.c",
            "extern int missing_c_symbol(int); int shim(int n) { return missing_c_symbol(n); }",
        );
        const missing = build();
        reject(missing);
        assert.match(missing.stderr, /missing_c_symbol/, describe(missing));
        assert.deepEqual(readFileSync(output), bytes);
    },
};
