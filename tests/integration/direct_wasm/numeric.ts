import assert from "node:assert/strict";
import { wasmFunction } from "../core-wasm.ts";
import { instantiateCore } from "../wasm-support.ts";
import type { Suite } from "../run.ts";

export const cases: Suite = {
    direct_wasm_numeric_options_and_beam_floats(context) {
        const source = String.raw`
use intrinsic;
export C fn product(a: i64, b: i64) -> i64 {
    return intrinsic.num.value_or(intrinsic.num.checked_mul(a, b), 83);
}
export C fn add(a: i64, b: i64) -> i64 {
    return intrinsic.num.value_or(intrinsic.num.checked_add(a, b), 83);
}
export C fn diff(a: u32, b: u32) -> i32 {
    return if intrinsic.num.is_ok(intrinsic.num.checked_sub(a, b)) { 1 } else { 0 };
}
export C fn exact(a: i64) -> u32 {
    return intrinsic.num.value_or(intrinsic.num.exact(u32, a), 83);
}
export C fn rounded(a: i64) -> u64 {
    return intrinsic.num.to_bits(intrinsic.num.value_or(intrinsic.num.round(f64, a, intrinsic.num.nearest_even), 0.0));
}
export C fn calc(a: u64, b: u64) -> u64 {
    const x = intrinsic.num.from_bits(f64, a);
    const y = intrinsic.num.from_bits(f64, b);
    if x < y { return intrinsic.num.to_bits(-(x + y)); }
    return intrinsic.num.to_bits((x - y) / y);
}
`;
        const buffer = new DataView(new ArrayBuffer(8));
        const toBits = (value: number) => {
            buffer.setFloat64(0, value, true);
            return buffer.getBigUint64(0, true);
        };
        const minimum = -(1n << 63n);
        const maximum = (1n << 63n) - 1n;
        for (const backend of ["direct-wasm", "c"]) {
            const [, instance] = instantiateCore(context, context.workspace(), source, backend, true);
            const product = wasmFunction(instance, "product", ["i64", "i64"], ["i64"]);
            for (const [a, b] of [
                [0n, minimum],
                [minimum, -1n],
                [-1n, minimum],
                [minimum, 1n],
                [1n << 32n, 1n << 32n],
                [-5n, -17n],
            ]) {
                const expected = a * b;
                assert.equal(product(a, b), expected < minimum || expected > maximum ? 83n : expected);
            }
            assert.equal(wasmFunction(instance, "add", ["i64", "i64"], ["i64"])(maximum, 1n), 83n);
            const diff = wasmFunction(instance, "diff", ["i32", "i32"], ["i32"]);
            assert.equal(diff(0, 1), 0);
            assert.equal(diff(-1, 1), 1);
            const exact = wasmFunction(instance, "exact", ["i64"], ["i32"]);
            assert.equal(exact(-1n), 83);
            assert.equal(exact(1n << 32n), 83);
            assert.equal(exact(0xffffffffn), -1);
            assert.equal(
                wasmFunction(instance, "rounded", ["i64"], ["u64"])((1n << 53n) + 1n),
                toBits(2 ** 53),
            );
            const calc = wasmFunction(instance, "calc", ["u64", "u64"], ["u64"]);
            for (const [x, y, expected] of [
                [1, 2, -3],
                [4, 2, 1],
            ]) {
                assert.equal(calc(toBits(x), toBits(y)), toBits(expected));
            }
        }
    },
};
