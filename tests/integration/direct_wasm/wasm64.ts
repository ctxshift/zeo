import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { coreModule, invoke, wasmEqual, wasmFunction, wasmResult } from "../core-wasm.ts";
import { checkFma, floatBits, nativeFma, randomBits } from "../fma-oracle.ts";
import { describe, reject, succeed } from "../support.ts";
import { compile64, compileCore, instantiateBytes, validateWasm, wasmText } from "../wasm-support.ts";
import type { Suite } from "../run.ts";

const MEMORY_AND_CALLBACKS = String.raw`
use intrinsic;
struct Seeds { enabled: bool, factor: f32, words: [u16; 2], }
static SEEDS: Seeds = Seeds { enabled: true, factor: 2.0, words: [3, 5] };
static CHOICE: Option<u64> = Option.Some(7);
static mut ZERO: [u32; 40960] = [0; 40960];

fn flip(value: bool) -> bool { return !value; }

export C fn select() -> Callback<bool, bool> { return flip; }

export C fn apply(callback: Callback<bool, bool>, value: bool) -> bool {
    return callback(value);
}

export C fn evaluate(n: usize) -> u64 {
    const bytes = b"abc";
    const suffix = intrinsic.mem.subslice(bytes, n, 3 - n);
    const text = match intrinsic.text.validate(suffix) {
        Result.Ok(value) => value,
        Result.Err(_) => { return 0; }
    };
    unsafe {
        const previous = ZERO[40959];
        ZERO[40959] = previous + 1;
        if select()(SEEDS.enabled) || SEEDS.factor != 2.0 { return 0; }
        const choice = match CHOICE { Option.Some(value) => value, Option.None => 0, };
        return choice + intrinsic.num.assert_exact(u64, previous)
            + intrinsic.num.assert_exact(u64, SEEDS.words[1])
            + intrinsic.num.assert_exact(u64, intrinsic.text.len(text));
    }
}

export C fn fuse(a: f64, b: f64, c: f64) -> f64 {
    return intrinsic.num.fma(a, b, c);
}

export C fn sentinel() -> usize {
    unsafe { return intrinsic.mem.raw_addr(intrinsic.mem.raw_from_addr(1311768467463790320)); }
}
`;
const MIXED_MANIFEST = `manifest-version = 1
wasi-sources = ['src/shim.c']
[package]
name = 'mixed'
version = '0.1.0'
source-root = 'src'
[targets.app]
kind = 'shared-library'
platform = 'wasm64-freestanding'
root-module = 'app'
`;

function checkMemoryAndCallbacks(instance: WebAssembly.Instance, canonicalBool: boolean): void {
    const slot = wasmFunction(instance, "select", [], ["i64"])();
    assert.ok(typeof slot === "bigint" && slot > 0n);
    const apply = wasmFunction(instance, "apply", ["i64", "i32"], ["i32"]);
    assert.equal(apply(slot, 0), 1);
    assert.equal(apply(slot, 1), 0);
    if (canonicalBool) assert.equal(apply(slot, 6), 0);
    const evaluate = wasmFunction(instance, "evaluate", ["i64"], ["u64"]);
    assert.equal(evaluate(1n), 14n);
    assert.equal(evaluate(3n), 13n);
    assert.equal(wasmFunction(instance, "sentinel", [], ["u64"])(), 0x1234_5678_9abc_def0n);
    const epsilon = 2 ** -52;
    assert.equal(
        wasmFunction(instance, "fuse", ["f64", "f64", "f64"], ["f64"])(1 + epsilon, 1 - epsilon, -1),
        -(epsilon * epsilon),
    );
    assert.throws(() => apply(0n, 0), WebAssembly.RuntimeError);
}

function atomicInstructions(wat: string) {
    return [
        ...wat.matchAll(
            /^\s+(i32|i64)\.atomic\.(load8_u|store8|rmw8\.cmpxchg_u|load|store|rmw\.add|rmw\.cmpxchg)\b([^\r\n]*)/gm,
        ),
    ].map(([, type, operator, argumentsText]) => {
        const naturallyAligned = operator.includes("8") ? 1 : type === "i64" ? 8 : 4;
        return [type, operator, Number(/\balign=(\d+)/.exec(argumentsText)?.[1] ?? naturallyAligned)];
    });
}

export const cases: Suite = {
    memory64_statics_slices_and_callbacks_execute(context) {
        const ws = context.workspace();
        ws.write("input.zeo", MEMORY_AND_CALLBACKS);
        for (const checks of [true, false]) {
            for (const backend of ["direct-wasm", "c"]) {
                succeed(compile64(context, ws, backend, checks, ["-o", "module.wasm"]));
                const bytes = readFileSync(ws.path("module.wasm"));
                if (backend === "direct-wasm")
                    assert.ok(bytes.length < 16_384, "zero static should not have data payload");
                const [instance] = instantiateBytes(bytes);
                checkMemoryAndCallbacks(instance, backend === "direct-wasm");
            }
        }
    },
    object_has_memory64_sections_and_relocations_without_sdk(context) {
        const ws = context.workspace();
        ws.write("input.zeo", MEMORY_AND_CALLBACKS);
        succeed(compile64(context, ws, "direct-wasm", true, ["--emit-object"]));
        const path = ws.path("build/input.o");
        validateWasm(context, path);
        const validator = context.wasmTool("validator");
        const wat = wasmText(context, path);
        assert.match(wat, /\(import "env" "__linear_memory" \(memory \(;\d+;\) i64 \d+\)\)/);
        assert.match(wat, /\(import "env" "__indirect_function_table" \(table \(;\d+;\) 1 funcref\)\)/);
        const description = context.exec(validator, ["objdump", path]);
        succeed(description);
        const sections = description.stdout
            .trim()
            .split(/\r?\n/)
            .map((line) => line.split("|")[0].trim());
        assert.deepEqual(
            sections.filter((name) => !["types", "imports", "functions"].includes(name)),
            [
                "elements",
                "data count",
                "code",
                "data",
                'custom "linking"',
                'custom "reloc.CODE"',
                'custom "target_features"',
            ],
        );
        const dump = context.exec(validator, ["dump", "--color", "never", path]);
        succeed(dump);
        assert.match(dump.stdout, /\b163840 bytes of data\b/);
        assert.match(dump.stdout, /Segment \{ name: "\.bss\.zeo_bss"/);
        const relocations = dump.stdout.split('name: "reloc.CODE"')[1]?.split('name: "target_features"')[0];
        assert.ok(relocations, "missing decoded reloc.CODE section");
        assert.match(relocations, /\| section 5$/m);
        for (const kind of [
            "FunctionIndexLeb",
            "TypeIndexLeb",
            "GlobalIndexLeb",
            "MemoryAddrSleb64",
            "TableIndexSleb64",
        ]) {
            assert.ok(relocations.includes(`ty: ${kind},`), `missing relocation kind ${kind}`);
        }
        const [features] = WebAssembly.Module.customSections(coreModule(path), "target_features");
        assert.ok(features);
        assert.match(Buffer.from(features).toString(), /memory64/);
    },
    mixed_memory64_callbacks_use_the_sdk_table_abi(context) {
        const ws = context.workspace();
        ws.write("package.toml", MIXED_MANIFEST);
        ws.write(
            "src/app/main.zeo",
            `${MEMORY_AND_CALLBACKS}
extern C fn c_apply(cb: Callback<bool, bool>, flag: bool) -> bool;
export C fn via_c(flag: bool) -> bool { unsafe { return c_apply(select(), flag); } }
`,
        );
        ws.write("src/shim.c", "_Bool c_apply(_Bool (*cb)(_Bool), _Bool flag) { return cb(flag); }");
        succeed(ws.zeo(["build", "--backend", "direct-wasm"]));
        const module = coreModule(ws.path("build/app.wasm"));
        checkMemoryAndCallbacks(new WebAssembly.Instance(module), true);
        const viaC = wasmFunction(new WebAssembly.Instance(module), "via_c", ["i32"], ["i32"]);
        assert.equal(viaC(0), 1);
        assert.equal(viaC(1), 0);
    },
    emit_object_rejects_unsupported_build_inputs(context) {
        const ws = context.workspace();
        const source = "export C fn run() -> i32 { return 42; }";
        ws.write("input.zeo", source);
        for (const command of ["build", "emit-c"]) {
            const result = ws.zeo([command, "input.zeo", "-o", "out.o", "--emit-object"]);
            reject(result);
            assert.match(result.stderr, /requires zeo build --backend direct-wasm/, describe(result));
            assert.ok(!existsSync(ws.path("out.o")));
        }
        ws.write("package.toml", MIXED_MANIFEST);
        ws.write("src/app/main.zeo", source);
        ws.write("src/shim.c", "int shim(void) { return 42; }");
        const result = ws.zeo(["build", "--backend", "direct-wasm", "--emit-object"]);
        reject(result);
        assert.match(result.stderr, /wasi-sources/, describe(result));
        assert.ok(!existsSync(ws.path("build/app.o")));
    },
    exact_fma_and_checked_conversions_in_both_profiles(context) {
        const ws = context.workspace();
        ws.write(
            "input.zeo",
            String.raw`
use intrinsic;
export C fn fma32(a: f32, b: f32, c: f32) -> f32 { return intrinsic.num.fma(a, b, c); }
export C fn fma64(a: f64, b: f64, c: f64) -> f64 { return intrinsic.num.fma(a, b, c); }
export C fn to_u64(value: f64) -> u64 {
    return intrinsic.num.value_or(intrinsic.num.round(u64, value, intrinsic.num.toward_zero), 42);
}
export C fn to_f64(value: u64) -> f64 {
    return intrinsic.num.value_or(intrinsic.num.round(f64, value, intrinsic.num.toward_negative), 0.0);
}
export C fn to_f32(value: f64) -> f32 {
    return intrinsic.num.value_or(intrinsic.num.round(f32, value, intrinsic.num.toward_positive), 0.0);
}
export C fn exact(value: f64) -> bool {
    return intrinsic.num.is_ok(intrinsic.num.exact(i32, value));
}
export C fn classify(value: f64) -> i32 {
    if intrinsic.num.is_nan(value) { return 1; }
    if intrinsic.num.is_inf(value) { return 2; }
    if intrinsic.num.signbit(value) { return 3; }
    return 4;
}
export C fn bitops(value: u16, count: u32) -> u16 {
    return intrinsic.num.byte_swap(intrinsic.num.rotate_right(value, count));
}
export C fn divide(value: i64, rhs: i64) -> i64 { return intrinsic.num.wrapping_div(value, rhs); }
`,
        );
        const samples: Parameters<typeof nativeFma>[1] = [];
        const next = randomBits(0x1afe_52bc_8186_52a3n);
        for (let i = 0; i < 400; i++) {
            for (const format of [64, 32] as const) {
                const shift = format === 64 ? 0n : 32n;
                const epsilon = 2 ** (format === 64 ? -52 : -23);
                const input: [bigint, bigint, bigint] =
                    i === 0
                        ? [
                              floatBits(format, 1 + epsilon),
                              floatBits(format, 1 - epsilon),
                              floatBits(format, -1),
                          ]
                        : [next() >> shift, next() >> shift, next() >> shift];
                samples.push({ format, input });
            }
        }
        const expected = nativeFma(context, samples);
        for (const checks of [true, false]) {
            succeed(compile64(context, ws, "direct-wasm", checks, ["-o", "module.wasm"]));
            const instance = new WebAssembly.Instance(coreModule(ws.path("module.wasm")));
            checkFma(instance, { 32: "fma32", 64: "fma64" }, expected, false, `wasm64 checks=${checks}`);
            const toU64 = wasmFunction(instance, "to_u64", ["f64"], ["u64"]);
            for (const [value, want] of [
                [NaN, 42n],
                [Infinity, 42n],
                [-0.5, 0n],
                [2 ** 64, 42n],
                [19.8, 19n],
            ] as const) {
                assert.equal(toU64(value), want);
            }
            const toF64 = wasmFunction(instance, "to_f64", ["u64"], ["f64"]);
            assert.equal(floatBits(64, Number(toF64(0xffff_ffff_ffff_ffffn))), floatBits(64, 2 ** 64) - 1n);
            const toF32 = wasmFunction(instance, "to_f32", ["f64"], ["f32"]);
            assert.equal(floatBits(32, Number(toF32(1 + 2 ** -24))), floatBits(32, 1) + 1n);
            assert.equal(toF32(-(2 ** -150)), -0);
            const exact = wasmFunction(instance, "exact", ["f64"], ["i32"]);
            assert.equal(exact(42), 1);
            assert.equal(exact(42.5), 0);
            const classify = wasmFunction(instance, "classify", ["f64"], ["i32"]);
            for (const [value, want] of [
                [NaN, 1],
                [-Infinity, 2],
                [-0, 3],
                [0, 4],
            ]) {
                assert.equal(classify(value), want);
            }
            const bitops = wasmFunction(instance, "bitops", ["i32", "i32"], ["i32"]);
            assert.equal(bitops(0x1234, 20), 0x2341);
            const divide = wasmFunction(instance, "divide", ["i64", "i64"], ["i64"]);
            const minimum = -(1n << 63n);
            assert.equal(divide(minimum, -1n), minimum);
            assert.throws(() => divide(minimum, 0n), WebAssembly.RuntimeError);
        }
    },
    large_layout_and_raw_pointer_offsets_use_target_width(context) {
        const workspace = context.workspace();
        workspace.write(
            "input.zeo",
            `
use intrinsic;
struct Big { words: [u64; 536870912], tail: u64 }
export C fn size() -> usize { return intrinsic.mem.size_of(Big); }
export C fn alignment() -> usize { return intrinsic.mem.align_of(Big); }
export C fn field_address(raw: RawPtr<Big>) -> usize {
    unsafe { return intrinsic.mem.raw_addr(intrinsic.mem.raw_ref(&raw[1].tail)); }
}
`,
        );
        const output = ["-o", "layout.wasm"];
        succeed(compile64(context, workspace, "direct-wasm", true, output));
        const bytes = readFileSync(workspace.path("layout.wasm"));
        const [instance] = instantiateBytes(bytes);
        const size = wasmFunction(instance, "size", [], ["u64"]);
        const alignment = wasmFunction(instance, "alignment", [], ["u64"]);
        const field_address = wasmFunction(instance, "field_address", ["u64"], ["u64"]);
        wasmEqual(wasmResult(invoke(size)), (1n << 32n) + 8n);
        wasmEqual(wasmResult(invoke(alignment)), 8);
        wasmEqual(wasmResult(invoke(field_address, 16)), (2n << 32n) + 24n);
        const rejected = compileCore(context, workspace, "wasm32-freestanding", "direct-wasm", true, output);
        reject(rejected);
        const diagnostic = rejected.stderr;
        assert.ok(diagnostic.includes("layout exceeds wasm32 address space"), `${diagnostic}`);
        wasmEqual(readFileSync(workspace.path("layout.wasm")), bytes);
        workspace.write(
            "input.zeo",
            `
use intrinsic;
struct LargeByteArray { bytes: [u8; 4294967296] }
export C fn size() -> usize { return intrinsic.mem.size_of(LargeByteArray); }
`,
        );
        succeed(compile64(context, workspace, "direct-wasm", true, output));
        const [largeArray] = instantiateBytes(readFileSync(workspace.path("layout.wasm")));
        assert.equal(wasmFunction(largeArray, "size", [], ["u64"])(), 1n << 32n);
    },
    objects_use_naturally_aligned_atomics_and_shared_memory_features(context) {
        const ws = context.workspace();
        const atomicTypes = [
            ["i32", "AtomicI32"],
            ["u32", "AtomicU32"],
            ["usize", "AtomicUsize"],
            ["i64", "AtomicI64"],
            ["u64", "AtomicU64"],
        ];
        let source = `use intrinsic;
static A_BOOL: AtomicBool = intrinsic.atomic.bool(true);
static SPIN: SpinLock<u32> = intrinsic.sync.spinlock(40);
`;
        for (const [name, type] of atomicTypes) {
            source += `static a_${name}: ${type} = intrinsic.atomic.${name}(0);\n`;
        }
        source += `export C fn exercise() -> i32 {
    if !intrinsic.atomic.load(&A_BOOL) { return 12; }
    intrinsic.atomic.store(&A_BOOL, false);
    match intrinsic.atomic.compare_exchange(&A_BOOL, false, true, Ordering.SeqCst, Ordering.Acquire) {
        Result.Ok(prev) => { if prev { return 13; } }
        Result.Err(_) => return 14,
    }
    var sg = intrinsic.sync.lock(&SPIN);
    const sp = intrinsic.sync.guard_get_mut(&mut sg);
    *sp = *sp + 2;
    intrinsic.sync.unlock(move sg);
    match intrinsic.sync.try_lock(&SPIN) {
        Option.Some(sg2) => {
            const val = *intrinsic.sync.guard_get(&sg2);
            intrinsic.sync.unlock(move sg2);
            if val != 42 { return 15; }
        }
        Option.None => return 16,
    }\n`;
        for (const [name] of atomicTypes) {
            source += `
    const v_${name} = intrinsic.atomic.load(&a_${name});
    intrinsic.atomic.store(&a_${name}, v_${name});
    const old_${name} = intrinsic.atomic.wrapping_fetch_add(&a_${name}, 1);
    match intrinsic.atomic.compare_exchange(&a_${name}, old_${name} + 1, 2, Ordering.SeqCst, Ordering.Acquire) {
        Result.Ok(_) => {}
        Result.Err(_) => return 1,
    }`;
        }
        source += `
    const cell = intrinsic.cell.i32(40);
    intrinsic.cell.set(&cell, intrinsic.cell.get(&cell) + 2);
    return intrinsic.cell.get(&cell);
}`;
        ws.write("input.zeo", source);
        for (const [platform, wide] of [
            ["wasm32-freestanding", false],
            ["wasm64-freestanding", true],
        ] as const) {
            succeed(
                compileCore(context, ws, platform, "direct-wasm", true, ["--emit-object", "-o", "atomic.o"]),
            );
            const object = ws.path("atomic.o");
            validateWasm(context, object);
            const [section] = WebAssembly.Module.customSections(coreModule(object), "target_features");
            assert.ok(section, "missing target_features");
            const bytes = Buffer.from(section);
            const features: string[] = [];
            let offset = 1;
            for (let i = 0; i < bytes[0]; i++) {
                assert.equal(bytes[offset++], 43, "target feature is not enabled");
                const length = bytes[offset++];
                features.push(bytes.subarray(offset, offset + length).toString());
                offset += length;
            }
            assert.equal(offset, bytes.length);
            assert.deepEqual(features, [
                "atomics",
                "bulk-memory",
                "mutable-globals",
                "sign-ext",
                ...(wide ? ["memory64"] : []),
            ]);
            const expected: (string | number)[][] = [
                ["i32", "load8_u", 1],
                ["i32", "store8", 1],
                ["i32", "rmw8.cmpxchg_u", 1],
                ["i32", "rmw.cmpxchg", 4],
                ["i32", "load", 4],
                ["i32", "store", 4],
                ["i32", "rmw.cmpxchg", 4],
                ["i32", "store", 4],
            ];
            for (const useWide of [false, false, wide, true, true]) {
                for (const op of ["load", "store", "rmw.add", "rmw.cmpxchg"]) {
                    expected.push([useWide ? "i64" : "i32", op, useWide ? 8 : 4]);
                }
            }
            assert.deepEqual(atomicInstructions(wasmText(context, object)), expected);
            succeed(compileCore(context, ws, platform, "direct-wasm", true, ["-o", "atomic.wasm"]));
            const standalone = ws.path("atomic.wasm");
            assert.deepEqual(atomicInstructions(wasmText(context, standalone)), []);
            assert.equal(
                wasmFunction(new WebAssembly.Instance(coreModule(standalone)), "exercise", [], ["i32"])(),
                42,
            );
        }
    },
};
