import assert from "node:assert/strict";
import { existsSync, statSync } from "node:fs";
import { dirname, join } from "node:path";
import { coreModule, wasmFunction } from "../core-wasm.ts";
import { succeed, type Context } from "../support.ts";
import { compileCore, exportedBody, validateWasm, wasmText, type Workspace } from "../wasm-support.ts";
import type { Suite } from "../run.ts";

const platforms = ["wasm32-freestanding", "wasm64-freestanding"] as const;
const minI64 = -(1n << 63n);
const maxI64 = (1n << 63n) - 1n;
const maxU64 = (1n << 64n) - 1n;
const unreachable = { name: "RuntimeError", message: /unreachable/i };
const divisionByZero = { name: "RuntimeError", message: /divide by zero/i };
const divisionOverflow = { name: "RuntimeError", message: /divide result unrepresentable|integer overflow/i };

function buildModule(context: Context, ws: Workspace, platform: string, profile: string, checks: boolean) {
    const output = ws.path("output.wasm");
    succeed(compileCore(context, ws, platform, "direct-wasm", checks, ["--profile", profile, "-o", output]));
    return moduleEvidence(context, output);
}

function moduleEvidence(context: Context, path: string) {
    validateWasm(context, path);
    const wat = wasmText(context, path);
    return { path, wat, instance: new WebAssembly.Instance(coreModule(path)) };
}

function instructions(text: string) {
    return [...text.matchAll(/^ {4,}([a-z][a-z0-9_.]*)(?=[ )\r\n]|$)([^;\r\n]*)/gm)].map(
        ([, name, operands]) => ({ name, operands: operands.trim().replace(/\)+$/, "") }),
    );
}

function hasMemoryInstruction(
    text: string,
    name: "i64.load" | "i64.store" | "i32.load" | "i32.store",
    offset: number | "nonzero",
    alignment: number,
): boolean {
    return instructions(text).some((op) => {
        if (op.name !== name) return false;
        const actualOffset = Number(/\boffset=(\d+)/.exec(op.operands)?.[1] ?? 0);
        const actualAlignment = Number(
            /\balign=(\d+)/.exec(op.operands)?.[1] ?? (name.startsWith("i64") ? 8 : 4),
        );
        return (
            actualAlignment === alignment &&
            (offset === "nonzero" ? actualOffset !== 0 : actualOffset === offset)
        );
    });
}

function linkObject(
    context: Context,
    ws: Workspace,
    platform: string,
    object: string,
    exports: string[],
): string {
    validateWasm(context, object);
    assert.equal(WebAssembly.Module.customSections(coreModule(object), "reloc.CODE").length, 1);
    const sdk = context.wasmTool("sdk");
    const linker = join(dirname(sdk), process.platform === "win32" ? "wasm-ld.exe" : "wasm-ld");
    assert.ok(existsSync(linker), `missing wasm-ld next to ${sdk}`);
    const output = ws.path("linked.wasm");
    const arch = platform === "wasm32-freestanding" ? "-mwasm32" : "-mwasm64";
    succeed(
        context.exec(linker, [arch, "--no-entry", ...exports, "-o", output, object], { cwd: ws.directory }),
    );
    return output;
}

function verifyRangeModule(
    wat: string,
    instance: WebAssembly.Instance,
    platform: string,
    checks: boolean,
): void {
    for (const name of ["read", "write", "sum", "product"]) {
        assert.doesNotMatch(exportedBody(wat, name), /\b(?:unreachable|i64\.(?:ge_u|gt_u|div_u))\b/, name);
    }
    for (const [name, offset, align] of [
        ["read", 8, 8],
        ["packed", 1, 1],
        ["raw", 0, 1],
    ] as const) {
        assert.ok(hasMemoryInstruction(exportedBody(wat, name), "i64.load", offset, align), name);
    }
    assert.ok(hasMemoryInstruction(exportedBody(wat, "write"), "i64.store", 8, 8));
    for (const name of ["division", "effect_comparison"]) {
        assert.doesNotMatch(exportedBody(wat, name), /\bi64\.ge_u\b/, name);
    }

    const read = wasmFunction(instance, "read", ["u64"], ["u64"]);
    const write = wasmFunction(instance, "write", ["u64", "u64"], []);
    assert.equal(read(1n), 11n);
    write(5n, 23n);
    assert.equal(read(1n), 23n);
    assert.equal(read(maxU64), 11n);
    assert.equal(wasmFunction(instance, "raw", ["u64"], ["u64"])(1n), 23n);
    assert.equal(wasmFunction(instance, "packed", ["u64"], ["u64"])(2n), 17n);
    const address = platform === "wasm64-freestanding" ? "u64" : "u32";
    assert.equal(wasmFunction(instance, "byte_at", [address], ["u32"])(1), 121);
    assert.equal(wasmFunction(instance, "sum", ["u64", "u64"], ["u64"])(maxU64, maxU64), 510n);
    assert.equal(wasmFunction(instance, "product", ["u64"], ["u64"])(maxU64), 765n);
    const divide = wasmFunction(instance, "division", ["u64"], ["u32"]);
    assert.equal(divide(2n), 0);
    assert.throws(() => divide(0n), divisionByZero);
    assert.equal(wasmFunction(instance, "effect_comparison", [], ["u32"])(), 0);
    assert.equal(wasmFunction(instance, "effects", [], ["u64"])(), 1n);
    for (const [name, wrapped] of [
        ["overflow", 0n],
        ["loop_overflow", 1n],
    ] as const) {
        const add = wasmFunction(instance, name, ["u64"], ["u64"]);
        if (checks) assert.throws(() => add(maxU64), unreachable, name);
        else assert.equal(add(maxU64), wrapped, name);
    }
    if (checks) {
        const bad = wasmFunction(instance, "wide_mask", ["u64"], ["u64"]);
        assert.throws(() => bad(4n), unreachable);
    }
}

function verifyDenseModule(instance: WebAssembly.Instance): void {
    const execute = wasmFunction(instance, "execute", ["u32"], ["u32"]);
    for (const [key, expected] of [
        [1, 12],
        [2, 17],
        [3, 23],
        [7, 29],
        [1, 16],
    ]) {
        assert.equal(execute(key), expected);
    }
    assert.equal(wasmFunction(instance, "read_tag", [], ["u32"])(), 1);
    assert.equal(wasmFunction(instance, "packed_value", [], ["u32"])(), 123_456);
}

export const cases: Suite = {
    direct_wasm_eliminates_proven_ranges_and_aligns_typed_indices(context) {
        const ws = context.workspace();
        ws.write(
            "input.zeo",
            String.raw`
use intrinsic;
repr(C) struct Row { pad: u8, val: u64 }
repr(C, packed) struct Packed { pad: u8, val: u64 }
static mut ROWS: [Row; 4] = [Row { pad: 0, val: 11 }; 4];
static PACKED: [Packed; 4] = [Packed { pad: 0, val: 17 }; 4];
static mut EFFECTS: u64 = 0;

export C fn read(i: u64) -> u64 { unsafe { return ROWS[i & 3].val; } }
export C fn wide_mask(i: u64) -> u64 { unsafe { return ROWS[i & 7].val; } }
export C fn write(i: u64, value: u64) -> void { unsafe { ROWS[i & 3].val = value; } }
export C fn packed(i: u64) -> u64 { return PACKED[i & 3].val; }
export C fn raw(i: u64) -> u64 {
    unsafe {
        const p = intrinsic.mem.raw_ptr_from_raw(Row, intrinsic.mem.raw_ref(&ROWS[0]));
        return p[intrinsic.num.assert_exact(usize, i)].val;
    }
}
export C fn byte_at(i: usize) -> u8 {
    const bytes = b"xy";
    return bytes[i];
}
export C fn sum(a: u64, b: u64) -> u64 { return (a & 255) + (b & 255); }
export C fn product(x: u64) -> u64 { return (x & 255) * 3; }
export C fn overflow(a: u64) -> u64 { return a + 1; }
export C fn loop_overflow(start: u64) -> u64 {
    var cursor = start;
    for i in 0..2 { cursor += 1; }
    return cursor;
}
export C fn division(divisor: u64) -> bool { return ((20 / divisor) & 7) >= 8; }
fn record() -> u64 {
    unsafe { EFFECTS = intrinsic.num.wrapping_add(EFFECTS, 1); }
    return 1;
}
export C fn effect_comparison() -> bool { return (record() & 7) >= 8; }
export C fn effects() -> u64 { unsafe { return EFFECTS; } }
`,
        );
        for (const platform of platforms) {
            for (const checks of [true, false]) {
                const { wat, instance } = buildModule(context, ws, platform, "iteration", checks);
                verifyRangeModule(wat, instance, platform, checks);
                const object = ws.path("ranges.o");
                succeed(
                    compileCore(context, ws, platform, "direct-wasm", checks, [
                        "--profile",
                        "iteration",
                        "--emit-object",
                        "-o",
                        object,
                    ]),
                );
                const linked = moduleEvidence(
                    context,
                    linkObject(context, ws, platform, object, ["--export-all"]),
                );
                verifyRangeModule(linked.wat, linked.instance, platform, checks);
            }
        }
    },
    direct_wasm_evaluates_constant_multiplier_expressions(context) {
        const ws = context.workspace();
        ws.write(
            "input.zeo",
            String.raw`
use intrinsic;
export C fn copied(x: u64) -> u64 {
    const a: u64 = 17;
    const b = a;
    return x * b;
}
export C fn expression(x: u64) -> u64 { return x * (10 + 7); }
export C fn compound(x: u64) -> u64 { var y = x; y *= (10 + 7); return y; }
export C fn checked(x: u64) -> u64 {
    return intrinsic.num.value_or(intrinsic.num.checked_mul(x, 10 + 7), 83);
}
inline fn inner(x: u64, n: u64) -> u64 { const copy = n; return x * copy; }
inline fn outer(x: u64, n: u64) -> u64 { return inner(x, n); }
export C fn nested(x: u64) -> u64 {
    const n: u64 = ((((8 * 5 - 2) / 2) % 18) << 4 | 3) ^ 2;
    return outer(x, n);
}
export C fn signed_product(x: i64) -> i64 {
    const n: i64 = ((~0 >> 1) & 1) + 2;
    return x * -n;
}
`,
        );
        const limit = maxU64 / 17n;
        for (const platform of platforms) {
            for (const checks of [true, false]) {
                const { wat, instance } = buildModule(context, ws, platform, "debug", checks);
                assert.doesNotMatch(wat, /\bi64\.div_[su]\b/);
                for (const name of ["copied", "expression", "compound", "nested", "checked"]) {
                    const mul = wasmFunction(instance, name, ["u64"], ["u64"]);
                    assert.equal(mul(limit), limit * 17n, name);
                    if (name === "checked") assert.equal(mul(limit + 1n), 83n);
                    else if (checks) assert.throws(() => mul(limit + 1n), unreachable, name);
                    else assert.equal(mul(limit + 1n), BigInt.asUintN(64, (limit + 1n) * 17n), name);
                }
                const mul = wasmFunction(instance, "signed_product", ["i64"], ["i64"]);
                const high = minI64 / -3n;
                assert.equal(mul(high), high * -3n);
                if (checks) assert.throws(() => mul(high + 1n), unreachable);
                else assert.equal(mul(high + 1n), BigInt.asIntN(64, (high + 1n) * -3n));
            }
        }
    },
    direct_wasm_preserves_trapping_multiplier_expressions(context) {
        const ws = context.workspace();
        ws.write(
            "input.zeo",
            String.raw`
use intrinsic;
export C fn division(x: i64) -> i64 { return x * (1 / 0); }
export C fn overflow(x: i64) -> i64 { return x * (9223372036854775807 + 1); }
export C fn shift_count(x: i64) -> i64 { return x * (1 << 64); }
export C fn shift_value(x: i64) -> i64 { return x * (4611686018427387904 << 1); }
export C fn signed_division(x: i64) -> i64 {
    return x * (-9223372036854775808 / -1);
}
export C fn checked(x: i64) -> i64 {
    return intrinsic.num.value_or(intrinsic.num.checked_mul(x, 1 / 0), 83);
}
`,
        );
        for (const platform of platforms) {
            const { instance } = buildModule(context, ws, platform, "debug", true);
            for (const [name, trap] of [
                ["division", divisionByZero],
                ["checked", divisionByZero],
                ["overflow", unreachable],
                ["shift_count", unreachable],
                ["shift_value", unreachable],
                ["signed_division", divisionOverflow],
            ] as const) {
                const mul = wasmFunction(instance, name, ["i64"], ["i64"]);
                assert.throws(() => mul(0n), trap, name);
            }
        }
    },
    direct_wasm_checks_constant_products_without_division(context) {
        const ws = context.workspace();
        const signed = [3n, -3n, -1n, minI64, 0n, 1n];
        const unsigned = [3n, maxU64, 0n, 1n];
        let source = "use intrinsic;\n";
        for (const [type, values] of [
            ["i64", signed],
            ["u64", unsigned],
        ] as const) {
            for (const [index, value] of values.entries()) {
                source += `export C fn ${type}_mul_${index}(value: ${type}) -> ${type} { return value * ${value}; }\n`;
                source += `export C fn ${type}_checked_${index}(value: ${type}) -> ${type} {
                    return intrinsic.num.value_or(intrinsic.num.checked_mul(value, ${value}), 83);
                }\n`;
            }
        }
        source += `export C fn compound(x: u64) -> u64 { var n = x; const factor: u64 = 3; n *= factor; return n; }
export C fn bounded(x: u64) -> u64 { return (x & 255) * 3; }
`;
        ws.write("input.zeo", source);
        const clamp = (value: bigint) => (value < minI64 ? minI64 : value > maxI64 ? maxI64 : value);
        for (const platform of platforms) {
            for (const checks of [true, false]) {
                const { wat, instance } = buildModule(context, ws, platform, "debug", checks);
                assert.doesNotMatch(wat, /\bi64\.div_[su]\b/);
                assert.doesNotMatch(exportedBody(wat, "bounded"), /\b(?:i64\.gt_u|unreachable)\b/);
                for (const [index, c] of signed.entries()) {
                    const mul = wasmFunction(instance, `i64_mul_${index}`, ["i64"], ["i64"]);
                    const checked = wasmFunction(instance, `i64_checked_${index}`, ["i64"], ["i64"]);
                    const lo = c === 0n || c === -1n ? 0n : minI64 / c;
                    const hi = c === 0n ? 0n : maxI64 / c;
                    for (const x of [
                        minI64,
                        maxI64,
                        lo,
                        clamp(lo - 1n),
                        clamp(lo + 1n),
                        hi,
                        clamp(hi - 1n),
                        clamp(hi + 1n),
                        -1n,
                        0n,
                        1n,
                        2n,
                    ]) {
                        const product = x * c;
                        const overflow = product < minI64 || product > maxI64;
                        assert.equal(checked(x), overflow ? 83n : product, `${x} * ${c}`);
                        if (checks && overflow) assert.throws(() => mul(x), unreachable);
                        else assert.equal(mul(x), BigInt.asIntN(64, product), `${x} * ${c}`);
                    }
                }
                for (const [index, c] of unsigned.entries()) {
                    const mul = wasmFunction(instance, `u64_mul_${index}`, ["u64"], ["u64"]);
                    const checked = wasmFunction(instance, `u64_checked_${index}`, ["u64"], ["u64"]);
                    const limit = c === 0n ? maxU64 : maxU64 / c;
                    for (const x of [0n, 1n, limit, limit === maxU64 ? limit : limit + 1n, maxU64]) {
                        const product = x * c;
                        assert.equal(checked(x), product > maxU64 ? 83n : product, `${x} * ${c}`);
                        if (checks && product > maxU64) assert.throws(() => mul(x), unreachable);
                        else assert.equal(mul(x), BigInt.asUintN(64, product), `${x} * ${c}`);
                    }
                }
                const compound = wasmFunction(instance, "compound", ["u64"], ["u64"]);
                assert.equal(compound(maxU64 / 3n), maxU64);
                if (checks) assert.throws(() => compound(maxU64 / 3n + 1n), unreachable);
                else assert.equal(compound(maxU64 / 3n + 1n), 2n);
            }
        }
    },
    direct_wasm_folds_checked_reference_member_offsets(context) {
        const ws = context.workspace();
        const source = String.raw`
struct Row { pad: u8, words: [u64; 3] }
struct Nested { tag: u32, rows: [Row; 2] }
repr(C, packed) struct Packed { pad: u8, word: u32 }
static mut RECORD: Nested = Nested { tag: 0, rows: [Row { pad: 0, words: [0; 3] }; 2] };
static mut PACKET: Packed = Packed { pad: 0, word: 0 };
static mut ARRAY: [u64; 4] = [0; 4];
fn get_nested(value: &Nested) -> u64 { return (*value).rows[1].words[2]; }
fn set_nested(value: &mut Nested, word: u64) -> void { (*value).rows[1].words[2] = word; }
fn get_packed(value: &Packed) -> u32 { return (*value).word; }
fn set_packed(value: &mut Packed, word: u32) -> void { (*value).word = word; }
inline fn pick(values: &[u64; 4], i: usize) -> u64 { return (*values)[i]; }
fn set_array(values: &mut [u64; 4], word: u64) -> void { (*values)[2] = word; }
export C fn read() -> u64 { unsafe { return get_nested(&RECORD); } }
export C fn write(word: u64) -> void { unsafe { set_nested(&mut RECORD, word); } }
export C fn packed_read() -> u32 { unsafe { return get_packed(&PACKET); } }
export C fn packed_write(word: u32) -> void { unsafe { set_packed(&mut PACKET, word); } }
export C fn array_read() -> u64 { unsafe { return pick(&ARRAY, 2); } }
export C fn array_write(word: u64) -> void { unsafe { set_array(&mut ARRAY, word); } }
`;
        for (const platform of platforms) {
            ws.write("input.zeo", source);
            const { wat } = buildModule(context, ws, platform, "debug", true);
            for (const offset of [16, 64]) {
                assert.ok(hasMemoryInstruction(wat, "i64.load", offset, 8));
                assert.ok(hasMemoryInstruction(wat, "i64.store", offset, 8));
            }
            assert.ok(hasMemoryInstruction(wat, "i32.load", 1, 1));
            assert.ok(hasMemoryInstruction(wat, "i32.store", 1, 1));
            assert.doesNotMatch(wat, /\b(?:unreachable|i(?:32|64)\.add)\b/);

            ws.write(
                "input.zeo",
                `${source}\nexport C fn out_of_bounds() -> u64 { unsafe { return pick(&ARRAY, 4); } }\n`,
            );
            const { instance } = buildModule(context, ws, platform, "debug", true);
            for (const [writer, reader, value] of [
                ["write", "read", 42n],
                ["array_write", "array_read", 123n],
            ] as const) {
                wasmFunction(instance, writer, ["u64"], [])(value);
                assert.equal(wasmFunction(instance, reader, [], ["u64"])(), value);
            }
            wasmFunction(instance, "packed_write", ["u32"], [])(345);
            assert.equal(wasmFunction(instance, "packed_read", [], ["u32"])(), 345);
            assert.throws(
                () => wasmFunction(instance, "out_of_bounds", [], ["u64"])(),
                WebAssembly.RuntimeError,
            );
        }
    },
    direct_wasm_forwards_unmodified_inline_arguments(context) {
        const ws = context.workspace();
        ws.write(
            "input.zeo",
            String.raw`
inline fn mask(value: i32) -> i32 { return value ^ 11; }
export C fn run(x: i32) -> i32 { return mask(x); }
`,
        );
        const { wat } = buildModule(context, ws, platforms[0], "debug", true);
        assert.doesNotMatch(wat, /\b(?:local\.(?:set|tee)|call)\b/);
        ws.write(
            "input.zeo",
            String.raw`
inline fn encode(left: i32, right: i32) -> i32 { return 10 * left + right; }
inline fn increment(n: &mut i32) -> i32 { *n += 1; return *n; }
export C fn run() -> i32 {
    var n: i32 = 5;
    var sum: i32 = encode(n, increment(&mut n));
    const zero: i32 = 0;
    for i in zero..3 { sum += encode(i, increment(&mut n)); }
    return sum;
}
`,
        );
        const { instance } = buildModule(context, ws, platforms[0], "debug", true);
        assert.equal(wasmFunction(instance, "run", [], ["i32"])(), 110);
    },
    direct_wasm_inline_constant_for_bounds_preserve_integer_ranges(context) {
        const ws = context.workspace();
        ws.write(
            "input.zeo",
            String.raw`
inline fn signed64(end: i64) -> i64 {
    const start: i64 = -2;
    var total: i64 = 0;
    for i in start..=end { total += i; }
    return total;
}
export C fn run() -> i64 {
    const signed32_start: i32 = -3;
    const unsigned32_start: u32 = 4294967294;
    const unsigned64_start: u64 = 18446744073709551614;
    var n: i64 = signed64(1);
    for i in signed32_start..-1 { n += 10; }
    for i in unsigned32_start..=4294967295 { n += 100; }
    for i in unsigned64_start..=18446744073709551615 { n += 1000; }
    for i in 0..0 { n += 10000; }
    return n;
}
`,
        );
        for (const platform of platforms) {
            const { wat, instance } = buildModule(context, ws, platform, "debug", true);
            const ops = instructions(wat);
            for (const [type, width, value, comparison] of [
                ["i64", 64, 1n, "gt_s"],
                ["i64", 64, -1n, "gt_u"],
                ["i32", 32, -1n, "gt_u"],
            ] as const) {
                assert.ok(
                    ops.some(
                        (op, i) =>
                            op.name === `${type}.const` &&
                            BigInt.asIntN(width, BigInt(op.operands)) === value &&
                            ops[i + 1]?.name === `${type}.${comparison}`,
                    ),
                    `missing ${type}.const ${value} followed by ${type}.${comparison}
${wat}`,
                );
            }
            assert.equal(wasmFunction(instance, "run", [], ["i64"])(), 2218n);
        }
    },
    direct_wasm_inline_scalar_loop_has_no_calls_or_stack(context) {
        const ws = context.workspace();
        ws.write(
            "input.zeo",
            String.raw`
use intrinsic;
fn twice(value: i32) -> i32 { return intrinsic.num.wrapping_mul(value, 2); }
inline fn step(dst: &mut i32, ordinal: i32, bias: i32) -> void {
    if ordinal == 0 { *dst += bias; return; }
    *dst = intrinsic.num.wrapping_add(twice(*dst), ordinal);
}
export C fn execute(limit: i32) -> i32 {
    var dst: i32 = 3;
    if false { const discarded = [1, 2, 3, 4]; }
    for ordinal in 0..limit { step(&mut dst, ordinal, 7); }
    return dst;
}
`,
        );
        for (const platform of platforms) {
            for (const profile of ["debug", "iteration", "shipping"]) {
                for (const checks of [true, false]) {
                    const { path, wat, instance } = buildModule(context, ws, platform, profile, checks);
                    const label = `${platform} ${profile} checks ${checks}`;
                    assert.doesNotMatch(wat, /\b(?:call|global\.(?:get|set))\b/, label);
                    assert.match(wat, /\bi32\.shl\b/, label);
                    assert.ok(statSync(path).size < 240, `${label}: ${statSync(path).size} bytes`);
                    const execute = wasmFunction(instance, "execute", ["i32"], ["i32"]);
                    assert.equal(execute(0), 3);
                    assert.equal(execute(4), 91);
                }
            }
        }
    },
    direct_wasm_inline_preserves_cleanup_argument_order_and_aliases(context) {
        const ws = context.workspace();
        ws.write(
            "input.zeo",
            String.raw`
inline fn digit(log: &mut i32, n: i32) -> i32 { *log = *log * 10 + n; return n; }
inline fn choose(ok: bool, a: i32, b: i32) -> Result<i32, i32> {
    if !ok { return Result.Err(b); }
    return Result.Ok(a);
}
inline fn process(log: &mut i32, ok: bool, a: i32, b: i32) -> Result<i32, i32> {
    defer { *log += 1; }
    errdefer { *log += 20; }
    const value = try choose(ok, a, b);
    return Result.Ok(value);
}
fn pair(a: &i32, b: &i32) -> i32 { return *a + *b; }
inline fn write_raw(value: &mut i32, alias: RawPtr<i32>) -> i32 {
    unsafe { intrinsic.mem.raw_ptr_write(alias, 17); }
    return *value;
}
export C fn raw_alias() -> i32 {
    var value: i32 = 5;
    unsafe {
        const alias = intrinsic.mem.raw_ptr_from_raw(i32, intrinsic.mem.raw_ref_mut(&mut value));
        return write_raw(&mut value, alias);
    }
}
export C fn execute(ok: bool) -> i32 {
    var log: i32 = 0;
    var trace: i32 = 0;
    const result = process(&mut log, ok, digit(&mut trace, 2), digit(&mut trace, 3));
    const both = pair(&trace, &trace);
    return match result { Result.Ok(v) => both * 10 + log + v, Result.Err(e) => both * 10 + log + e, };
}
`,
        );
        for (const platform of platforms) {
            const { wat, instance } = buildModule(context, ws, platform, "debug", true);
            assert.doesNotMatch(wat, /\bcall\b/);
            const execute = wasmFunction(instance, "execute", ["i32"], ["i32"]);
            assert.equal(execute(1), 463);
            assert.equal(execute(0), 484);
            assert.equal(wasmFunction(instance, "raw_alias", [], ["i32"])(), 17);
        }
    },
    direct_wasm_keeps_recursive_functions_and_live_traps(context) {
        const ws = context.workspace();
        ws.write(
            "input.zeo",
            String.raw`
inline fn even(n: i32) -> bool { if n == 0 { return true; } return odd(n - 1); }
inline fn odd(n: i32) -> bool { if n == 0 { return false; } return even(n - 1); }
export C fn loop_test(n: i32) -> i32 {
    while true {
        if !even(n) { break; }
        return n;
    }
    return 0;
}

export C fn shifts(n: i32) -> i32 { return (~n >> 3) << 2; }
export C fn may_trap(n: u32, count: u32) -> u32 { return n << count; }
export C fn wraps(n: u32, count: u32) -> u32 {
    return intrinsic.num.wrapping_shr(n, count);
}
export C fn branches(n: i32) -> i32 {
    return if true { n + 1 } else { n / 0 };
}
`,
        );
        for (const platform of platforms) {
            for (const checks of [true, false]) {
                const { wat, instance } = buildModule(context, ws, platform, "shipping", checks);
                assert.match(wat, /\bcall\b/);
                assert.match(wat, /\bi32\.shr_s\b/);
                assert.doesNotMatch(wat, /\bi64\.(?:shl|shr_[su]|div_s)\b/);
                const loop = wasmFunction(instance, "loop_test", ["i32"], ["i32"]);
                assert.equal(loop(10), 10);
                assert.equal(loop(11), 0);
                assert.equal(wasmFunction(instance, "shifts", ["i32"], ["i32"])(23), -12);
                assert.equal(wasmFunction(instance, "branches", ["i32"], ["i32"])(41), 42);
                const mayTrap = wasmFunction(instance, "may_trap", ["u32", "u32"], ["u32"]);
                assert.equal(mayTrap(7, 3), 56);
                if (checks) assert.throws(() => mayTrap(1, 32), WebAssembly.RuntimeError);
                else assert.equal(mayTrap(1, 32), 0);
                const wraps = wasmFunction(instance, "wraps", ["u32", "u32"], ["u32"]);
                assert.throws(() => wraps(1, 32), WebAssembly.RuntimeError);
            }
        }
    },
    direct_wasm_inline_stack_is_reserved_only_on_the_taken_path(context) {
        const ws = context.workspace();
        ws.write(
            "input.zeo",
            String.raw`
inline fn needs_stack(index: usize) -> u8 {
    const bytes: [u8; 9000000] = [1; 9000000];
    return bytes[index];
}
export C fn execute(take: bool) -> u8 {
    if take { return needs_stack(0); }
    return 42;
}
`,
        );
        for (const platform of platforms) {
            const { wat, instance } = buildModule(context, ws, platform, "shipping", true);
            assert.doesNotMatch(wat, /\bcall\b/);
            const execute = wasmFunction(instance, "execute", ["i32"], ["i32"]);
            assert.equal(execute(0), 42);
            assert.throws(() => execute(1), WebAssembly.RuntimeError);
            assert.equal(execute(0), 42);
        }
    },
    direct_wasm_dense_matches_and_relocated_aligned_accesses(context) {
        const ws = context.workspace();
        ws.write(
            "input.zeo",
            String.raw`
struct State { tag: u8, words: [u32; 4] }
repr(C, packed) struct Packed { prefix: u8, value: u32 }
static mut STATE: State = State { tag: 1, words: [11, 17, 23, 29] };
static PACKED: Packed = Packed { prefix: 2, value: 123456 };
enum Op { Add, Sub, Swap, Value { number: u32 } }
fn opcode(key: u32) -> Op {
    return match key { 1 => Op.Add, 2 => Op.Sub, 3 => Op.Swap, _ => Op.Value { number: key }, };
}
export C fn execute(key: u32) -> u32 {
    unsafe {
        const stamp = STATE.tag;
        STATE.words[0] += 1;
        return match opcode(key) {
            Op.Add => STATE.words[0], Op.Sub => STATE.words[1], Op.Swap => STATE.words[2],
            Op.Value { number } => STATE.words[number & 3],
        };
    }
}
export C fn read_tag() -> u8 { unsafe { return STATE.tag; } }
export C fn packed_value() -> u32 { return PACKED.value; }
`,
        );
        for (const platform of platforms) {
            const { wat, instance } = buildModule(context, ws, platform, "iteration", true);
            assert.equal(instructions(wat).filter(({ name }) => name === "br_table").length, 2);
            assert.ok(hasMemoryInstruction(wat, "i32.load", "nonzero", 4));
            assert.ok(hasMemoryInstruction(wat, "i32.load", 1, 1));
            assert.match(wat, /\bi(?:32|64)\.shl\b/);
            verifyDenseModule(instance);

            succeed(compileCore(context, ws, platform, "direct-wasm", true, ["--emit-object"]));
            const linked = moduleEvidence(
                context,
                linkObject(context, ws, platform, ws.path("build/input.o"), [
                    "--export=execute",
                    "--export=read_tag",
                    "--export=packed_value",
                ]),
            );
            verifyDenseModule(linked.instance);
        }
    },
};
