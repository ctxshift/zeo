import assert from "node:assert/strict";
import { coreModule, memoryExport, typedExport } from "./core-wasm.ts";
import { existsSync, readFileSync } from "node:fs";
import { succeed, reject, type Context } from "./support.ts";
import { validateWasm, wasmText, type Workspace } from "./wasm-support.ts";
import type { Suite } from "./run.ts";

const DEPENDENCIES = `[dependencies]
std = { registry = 'zeo', package = 'zeo-std', version = '0.2.4' }`;
const APP = "use std; export C fn increment(x: u32) -> u32 { return std.num.wrapping_add(x, 1); }";
const targets = ["wasm32", "wasm64"];

function buildTargets(ws: Workspace, sources: string, selection: string): void {
    ws.write(
        "package.toml",
        `manifest-version = 1
${sources}
[package]
name = 'consumer'
version = '1.0.0'
source-root = 'src'
${DEPENDENCIES}
[targets.wasm32]
kind = 'shared-library'
root-module = 'app'
platform = 'wasm32-freestanding'
${selection}
[targets.wasm64]
kind = 'shared-library'
root-module = 'app'
platform = 'wasm64-freestanding'
${selection}
[targets.host]
kind = 'executable'
root-module = 'host'
`,
    );
    succeed(ws.zeo(["lock", "package.toml", "--package-cache", "store"]));
}

function packageStore(ws: Workspace, header: string): void {
    ws.write(
        "store/zeo/zeo-std/0.2.4/package.toml",
        `manifest-version = 1
common-sources = ['src/native/shim.c']
[package]
name = 'zeo-std'
namespace = 'std'
version = '0.2.4'
source-root = 'src'
[dependencies]
core = { registry = 'zeo', package = 'zeo-core', version = '0.2.3' }
`,
    );
    ws.write(
        "store/zeo/zeo-std/0.2.4/src/native/shim.c",
        "extern unsigned core_step(unsigned); unsigned std_step(unsigned x) { return core_step(x); }\n",
    );
    ws.write(
        "store/zeo/zeo-core/0.2.3/package.toml",
        `manifest-version = 1
common-sources = ['src/native/core.c']
[package]
name = 'zeo-core'
namespace = 'core'
version = '0.2.3'
source-root = 'src'
[dependencies]
helper = { registry = 'zeo', package = 'helper', version = '1.0.0' }
`,
    );
    ws.write(
        "store/zeo/zeo-core/0.2.3/src/native/core.c",
        `${header}\nextern unsigned leaf(unsigned); unsigned core_step(unsigned x) { return leaf(x); }\n`,
    );
    ws.write(
        "store/zeo/helper/1.0.0/package.toml",
        `manifest-version = 1
common-sources = ['src/leaf.c']
[package]
name = 'helper'
version = '1.0.0'
source-root = 'src'
`,
    );
    ws.write("store/zeo/helper/1.0.0/src/leaf.c", `${header}\nunsigned leaf(unsigned x) { return x+1; }\n`);
}

function checkMemoryWidth(context: Context, path: string, target: string): void {
    const wat = wasmText(context, path);
    const memory = /\(memory (?:\$[^\s]+ )?(?:\(;\d+;\) )?(?:(i64) )?\d+/.exec(wat);
    assert.ok(memory, `missing memory declaration in ${target}:\n${wat}`);
    assert.equal(memory[1], target === "wasm64" ? "i64" : undefined, memory[0]);
}

function checkIncrement(context: Context, ws: Workspace, target: string): void {
    const path = ws.path("app.wasm");
    const module = coreModule(path);
    assert.deepEqual(WebAssembly.Module.imports(module), [], `unexpected import in ${target}`);
    const instance = new WebAssembly.Instance(module);
    memoryExport(instance, "memory");
    checkMemoryWidth(context, path, target);
    const increment = typedExport(instance, "increment", ["i32"], ["i32"]);
    assert.equal(increment(41), 42);
    assert.equal(increment(0xffffffff), 0);
}

function checkModules(context: Context, ws: Workspace): void {
    for (const target of targets) {
        succeed(
            ws.zeo([
                "build",
                "package.toml",
                "--target",
                target,
                "--locked",
                "--package-cache",
                "store",
                "-o",
                "app.wasm",
            ]),
        );
        checkIncrement(context, ws, target);
    }
}

function buildTarget(ws: Workspace, target: string, backend: string, options: string[]): string {
    const output = ws.zeo([
        "build",
        "package.toml",
        "--target",
        target,
        "--locked",
        "--package-cache",
        "store",
        "--backend",
        backend,
        "--explain",
        ...options,
    ]);
    succeed(output);
    return output.stderr;
}

function checkUnusedNativeSources(context: Context, ws: Workspace): void {
    for (const target of targets) {
        for (const warm of [false, true]) {
            const explain = buildTarget(ws, target, "direct-wasm", ["--emit-object", "-o", "app.o"]);
            assert.doesNotMatch(explain, /^(object |C |link:)/m);
            if (warm) assert.match(explain, /check: reused/);
        }
        const path = ws.path("app.o");
        validateWasm(context, path);
        const object = coreModule(path);
        const imports = WebAssembly.Module.imports(object);
        assert.ok(
            imports.some(({ kind }) => kind === "memory"),
            `missing memory import in ${target}`,
        );
        assert.ok(
            imports.every(({ kind }) => kind !== "function"),
            JSON.stringify(imports),
        );
        assert.equal(WebAssembly.Module.customSections(object, "linking").length, 1);
        checkMemoryWidth(context, path, target);
        assert.match(buildTarget(ws, target, "direct-wasm", ["-o", "app.wasm"]), /check: reused/);
        checkIncrement(context, ws, target);
        buildTarget(ws, target, "c", ["-o", "app.wasm"]);
        checkIncrement(context, ws, target);
    }
}

function checkFreestandingMatchImports(context: Context, backend: string): void {
    const ws = context.workspace();
    packageStore(ws, "#error native package selected after exhaustive return");
    ws.write(
        "store/zeo/zeo-std/0.2.4/src/ops/main.zeo",
        `use std; extern C fn std_step(x: u32) -> u32;
        pub fn step<comptime EXITS: bool, comptime DISPATCH: bool, comptime DISCARD: bool>(x: u32) -> u32 {
            comptime if DISCARD {
                _ = match x { 41 => { return 42; } _ => { return std.num.wrapping_add(x, 1); } };
            } else {
                comptime if EXITS {
                    comptime if DISPATCH {
                        dispatch match x { 41 => { return 42; } _ => { return std.num.wrapping_add(x, 1); } }
                    } else {
                        match x { 41 => { return 42; } _ => { return std.num.wrapping_add(x, 1); } }
                    }
                } else {
                    _ = match x { _ if x == 41 => { return 42; } _ => 0 };
                }
            }
            unsafe { return std_step(x); }
        }`,
    );
    for (const [exits, dispatch, discard] of [
        [true, false, false],
        [true, true, false],
        [true, false, true],
        [false, false, false],
    ]) {
        if (!exits) {
            packageStore(ws, "");
            ws.write(
                "store/zeo/zeo-std/0.2.4/src/native/shim.c",
                "extern unsigned core_step(unsigned); unsigned std_step(unsigned x) { return x == 41 ? 1000 : core_step(x); }",
            );
        }
        ws.write(
            "src/app/main.zeo",
            `use std.ops as ops; export C fn increment(x: u32) -> u32 {
                    return ops.step::<comptime ${exits}, comptime ${dispatch}, comptime ${discard}>(x);
                }`,
        );
        buildTargets(ws, "", "native-dependencies = []");
        for (const target of targets) {
            buildTarget(ws, target, backend, ["-o", "app.wasm"]);
            checkIncrement(context, ws, target);
        }
    }
}

export const cases: Suite = {
    freestanding_intrinsics_skip_hosted_shims_and_keep_root_native_sources(context) {
        const ws = context.workspace();
        packageStore(
            ws,
            `#ifdef __wasm__
#error hosted-only header dependency
#endif`,
        );
        ws.write("src/app/main.zeo", APP);
        ws.write(
            "src/host/main.zeo",
            "extern C fn std_step(x: u32) -> u32; fn main() -> i32 { unsafe { if std_step(41) == 42 { return 0; } } return 1; }",
        );
        buildTargets(ws, "", "");
        const host = context.zeo(
            ["build", "--target", "host", "--locked", "--package-cache", "store", "-o", ws.executable()],
            { cwd: ws.directory },
        );
        succeed(host);
        succeed(ws.runExe());
        checkModules(context, ws);
        ws.write(
            "src/app/main.zeo",
            "use std; extern C fn one() -> u32; export C fn increment(x: u32) -> u32 { unsafe { return std.num.wrapping_add(x, one()); } }",
        );
        ws.write("src/native/root.c", "unsigned one(void) { return 1; }");
        buildTargets(ws, "wasi-sources = ['src/native/root.c']", "native-dependencies = []");
        checkModules(context, ws);
        const skippedSource = "store/zeo/zeo-core/0.2.3/src/native/core.c";
        const original = readFileSync(ws.path(skippedSource));
        const collision = ws.zeo([
            "build",
            "--target",
            "wasm32",
            "--locked",
            "--package-cache",
            "store",
            "-o",
            skippedSource,
        ]);
        reject(collision);
        assert.deepEqual(readFileSync(ws.path(skippedSource)), original);
    },
    freestanding_native_calls_retain_the_transitive_c_dependency(context) {
        const ws = context.workspace();
        packageStore(ws, "");
        ws.write(
            "store/zeo/zeo-std/0.2.4/src/ops/ops.zeo",
            "extern C fn std_step(x: u32) -> u32; pub fn step(x: u32) -> u32 { unsafe { return std_step(x); } }",
        );
        ws.write(
            "src/app/main.zeo",
            "use std.ops as ops; export C fn increment(x: u32) -> u32 { return ops.step(x); }",
        );
        buildTargets(ws, "", "native-dependencies = []");
        checkModules(context, ws);
        ws.write(
            "src/app/main.zeo",
            "extern C fn root_step(x: u32) -> u32; export C fn increment(x: u32) -> u32 { unsafe { return root_step(x); } }",
        );
        ws.write(
            "src/native/root.c",
            "extern unsigned std_step(unsigned); unsigned root_step(unsigned x) { return std_step(x); }",
        );
        for (const selection of ["", "native-dependencies = ['std']"]) {
            buildTargets(ws, "wasi-sources = ['src/native/root.c']", selection);
            checkModules(context, ws);
        }
    },
    freestanding_integer_calls_skip_unused_core_foreign_declarations(context) {
        const ws = context.workspace();
        packageStore(ws, "#error unused Core native code");
        ws.write(
            "store/zeo/zeo-core/0.2.3/src/decimal/main.zeo",
            `use core; extern C fn core_step(x: u32) -> u32; extern C fn parse_float() -> f64;
        pub fn unused_wrapper(x: u32) -> u32 { unsafe { return core_step(x); } }
        pub fn integer_step(x: u32) -> u32 { return core.num.wrapping_add(x, 1); }`,
        );
        ws.write(
            "store/zeo/zeo-std/0.2.4/src/ops/main.zeo",
            "use core.decimal as decimal; pub fn step(x: u32) -> u32 { return decimal.integer_step(x); }",
        );
        ws.write(
            "src/app/main.zeo",
            "use std.ops as ops; export C fn increment(x: u32) -> u32 { return ops.step(x); }",
        );
        buildTargets(ws, "", "");
        checkUnusedNativeSources(context, ws);
    },
    freestanding_specialization_skips_comptime_dead_std_foreign_call(context) {
        const ws = context.workspace();
        packageStore(ws, "#error unused Std native dependency");
        ws.write(
            "store/zeo/zeo-std/0.2.4/src/ops/main.zeo",
            `use std; extern C fn std_step(x: u32) -> u32;
        pub fn step<comptime HOSTED: bool>(x: u32) -> u32 {
            comptime if HOSTED { unsafe { return std_step(x); } }
            return std.num.wrapping_add(x, 1);
        }`,
        );
        ws.write(
            "src/app/main.zeo",
            `use std.ops as ops; export C fn increment(x: u32) -> u32 {
            return ops.step::<comptime false>(x);
        }`,
        );
        buildTargets(ws, "", "");
        checkUnusedNativeSources(context, ws);
    },
    freestanding_c_skips_imports_after_comptime_selected_return(context) {
        const ws = context.workspace();
        packageStore(ws, "#error native package selected after unconditional return");
        ws.write(
            "store/zeo/zeo-std/0.2.4/src/ops/main.zeo",
            `use std; extern C fn std_step(x: u32) -> u32;
        pub fn step<comptime FALLBACK: bool>(x: u32) -> u32 {
            comptime if FALLBACK {
                if x == 41 { return 42; } else { { return std.num.wrapping_add(x, 1); } }
            }
            unsafe { return std_step(x); }
        }`,
        );
        for (const fallback of [true, false]) {
            ws.write(
                "src/app/main.zeo",
                `use std.ops as ops; export C fn increment(x: u32) -> u32 {
                    return ops.step::<comptime ${fallback}>(x);
                }`,
            );
            if (!fallback) {
                packageStore(ws, "");
            }
            buildTargets(ws, "", "native-dependencies = []");
            for (const target of ["wasm32", "wasm64"]) {
                buildTarget(ws, target, "c", ["--profile", "debug", "-o", "app.wasm"]);
                checkIncrement(context, ws, target);
            }
        }
    },
    freestanding_c_selects_imports_by_match_fallthrough(context) {
        checkFreestandingMatchImports(context, "c");
    },
    freestanding_direct_wasm_selects_imports_by_match_fallthrough(context) {
        checkFreestandingMatchImports(context, "direct-wasm");
    },
    freestanding_address_taken_function_keeps_its_native_dependency(context) {
        const ws = context.workspace();
        packageStore(ws, "");
        ws.write(
            "store/zeo/zeo-std/0.2.4/src/ops/main.zeo",
            `extern C fn std_step(x: u32) -> u32;
        fn step(x: u32) -> u32 { unsafe { return std_step(x); } }
        pub fn select() -> Callback<u32, u32> { return step; }`,
        );
        ws.write(
            "src/app/main.zeo",
            `use std.ops as ops; export C fn increment(x: u32) -> u32 {
            const callback = ops.select();
            return callback(x);
        }`,
        );
        buildTargets(ws, "", "native-dependencies = []");
        for (const target of ["wasm32", "wasm64"]) {
            for (const backend of ["direct-wasm", "c"]) {
                buildTarget(ws, target, backend, ["-o", "app.wasm"]);
                checkIncrement(context, ws, target);
            }
            const object = ws.zeo([
                "build",
                "--target",
                target,
                "--locked",
                "--package-cache",
                "store",
                "--backend",
                "direct-wasm",
                "--emit-object",
                "-o",
                "app.o",
            ]);
            const stderr = object.stderr;
            reject(object);
            assert.ok(stderr.includes("does not support native sources"), `${stderr}`);
            assert.ok(!existsSync(ws.path("app.o")));
        }
        ws.write(
            "store/zeo/zeo-std/0.2.4/src/ops/main.zeo",
            `extern C fn std_step(x: u32) -> u32;
        fn step(x: u32) -> u32 { unsafe { return std_step(x); } }
        static STEP: Callback<u32, u32> = step;
        pub fn select() -> Callback<u32, u32> { return STEP; }`,
        );
        buildTargets(ws, "", "native-dependencies = []");
        checkModules(context, ws);
    },
};
