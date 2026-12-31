import assert from "node:assert/strict";
import { readdirSync } from "node:fs";
import { join } from "node:path";
import { cSymbol, describe, expectPanic, read, reject, splitOnce, succeed, type Suite } from "./support.ts";

function f64Bits(value: number): bigint {
    const view = new DataView(new ArrayBuffer(8));
    view.setFloat64(0, value);
    return view.getBigUint64(0);
}

const POISON_FP = `
#include <fenv.h>
#include <stdint.h>
#include <stdlib.h>
#if defined(__x86_64__) || defined(_M_X64)
#include <xmmintrin.h>
#elif defined(_M_ARM64)
#include <arm64intr.h>
#include <intrin.h>
#endif
static void poison_fp(int rounding) {
    if (fesetround(rounding) != 0) abort();
#if defined(__x86_64__) || defined(_M_X64)
    _mm_setcsr(_mm_getcsr() | 0x8040);
#elif defined(__aarch64__) || defined(_M_ARM64)
    const uint64_t flush_to_zero = UINT64_C(1) << 24;
    const uint64_t divide_by_zero_trap = UINT64_C(1) << 9;
#if defined(_M_ARM64)
    uint64_t fpcr = (uint64_t)_ReadStatusReg(ARM64_FPCR);
    _WriteStatusReg(ARM64_FPCR, (__int64)(fpcr | flush_to_zero | divide_by_zero_trap));
    __isb(_ARM64_BARRIER_SY);
    fpcr = (uint64_t)_ReadStatusReg(ARM64_FPCR);
#else
    uint64_t fpcr;
    __asm__ __volatile__("mrs %0, fpcr" : "=r" (fpcr));
    fpcr |= flush_to_zero | divide_by_zero_trap;
    __asm__ __volatile__("msr fpcr, %0\\n\\tisb" : : "r" (fpcr) : "memory");
    __asm__ __volatile__("mrs %0, fpcr" : "=r" (fpcr));
#endif
    if ((fpcr & flush_to_zero) == 0) abort();
#endif
}
`;

export const cases: Suite = {
    executes_strict_floating_arithmetic_across_profiles(context) {
        const workspace = context.workspace();
        const source = workspace.source(
            `fn single(a: f32, b: f32) -> bool {
        const c: f32 = 0.1;
        return a + b == 3.5 && a - b == 0.5 && a * b == 3.0 && a / b > 1.3333
            && -a < 0.0 && c == 0.100000001490116119384765625;
    }
    fn double(a: f64, b: f64) -> bool {
        return a + b == 3.5 && a - b == 0.5 && a * b == 3.0 && a / b > 1.3333333333333;
    }
    fn main() -> i32 { if single(2.0, 1.5) && double(2.0, 1.5) { return 42; } return 1; }`,
        );
        for (const profile of ["debug", "iteration", "shipping"]) {
            const build = context.zeo(["build", source, "-o", workspace.executable(), "--profile", profile, "--no-cache"]);
            succeed(build);
            assert.equal(workspace.runExe().status, 42, `${profile}`);
        }
    },

    preserves_float_rounding_special_values_and_explicit_fma(context) {
        const workspace = context.workspace();
        const source = workspace.source(`fn single(n: f32, tiny: f32, maximum: f32, a: f32, b: f32) -> bool {
        const zero: f32 = 0.0;
        const nan = zero / zero;
        return n + 1.0 == n && (n + 1.0) - n == 0.0 && n + 3.0 == 16777220.0
            && tiny > zero && tiny * 0.5 == zero && tiny * 1.5 == tiny + tiny
            && intrinsic.num.signbit(-zero) && !intrinsic.num.signbit(zero) && intrinsic.num.signbit(-tiny * 0.5)
            && intrinsic.num.is_nan(nan) && nan != nan && !(nan < zero) && !(nan >= zero)
            && intrinsic.num.is_inf(maximum * 2.0) && intrinsic.num.is_inf(1.0 / zero) && intrinsic.num.signbit(-1.0 / zero)
            && a * b - 1.0 == zero && intrinsic.num.fma(a, b, -1.0) == -1.4210854715202004e-14;
    }
    fn double(n: f64, tiny: f64, maximum: f64, a: f64, b: f64) -> bool {
        const zero: f64 = 0.0;
        return n + 1.0 == n && n + 3.0 == 9007199254740996.0
            && tiny > zero && tiny * 0.5 == zero && intrinsic.num.signbit(-zero)
            && intrinsic.num.is_inf(maximum * 2.0) && intrinsic.num.is_nan(zero / zero)
            && a * b - 1.0 == zero && intrinsic.num.fma(a, b, -1.0) == -4.930380657631324e-32;
    }
    fn main() -> i32 {
        if single(16777216.0, 1.401298464324817e-45, 340282346638528859811704183484516925440.0, 1.00000011920928955078125, 0.99999988079071044921875)
            && double(9007199254740992.0, 4.9406564584124654e-324, 1.7976931348623157e308, 1.0000000000000002220446049250313080847263336181640625, 0.9999999999999997779553950749686919152736663818359375) { return 42; } return 1;
    }`);
        for (const [profile, checks] of [
            ["debug", "on"],
            ["iteration", "on"],
            ["shipping", "on"],
            ["shipping", "off"],
        ]) {
            const build = context.zeo(["build", source, "-o", workspace.executable(), "--profile", profile, "--runtime-checks", checks, "--no-cache"]);
            succeed(build);
            assert.equal(workspace.runExe().status, 42, `${profile}/${checks}`);
        }
    },

    preserves_exact_float_bits_across_profiles(context) {
        const workspace = context.workspace();
        const source = workspace.source(
            `use intrinsic;
fn f32_bits(value: f32) -> u32 { return intrinsic.num.to_bits(value); }
fn f64_bits(value: f64) -> u64 { return intrinsic.num.to_bits(value); }
fn main() -> i32 {
    if intrinsic.num.to_bits(intrinsic.num.from_bits(f32, 0x80000000)) != 0x80000000 { return 1; }
    if intrinsic.num.to_bits(intrinsic.num.from_bits(f64, 0x8000000000000000)) != 0x8000000000000000 { return 2; }
    if f32_bits(intrinsic.num.from_bits(f32, 1)) != 1 { return 3; }
    if f64_bits(intrinsic.num.from_bits(f64, 1)) != 1 { return 4; }
    if f32_bits(intrinsic.num.from_bits(f32, 0x7f7fffff)) != 0x7f7fffff { return 5; }
    if f64_bits(intrinsic.num.from_bits(f64, 0x7fefffffffffffff)) != 0x7fefffffffffffff { return 6; }
    if !intrinsic.num.is_inf(intrinsic.num.from_bits(f64, 0x7ff0000000000000)) { return 7; }
    if f64_bits(intrinsic.num.from_bits(f64, 0x7ff8000000001234)) != 0x7ff8000000001234 { return 8; }
    if intrinsic.num.to_bits(-0.0) != 0x8000000000000000 { return 9; }
    return 42;
}`,
        );
        for (const profile of ["debug", "iteration", "shipping"]) {
            const build = context.zeo(["build", source, "-o", workspace.executable(), "--profile", profile, "--no-cache"]);
            succeed(build);
            assert.equal(workspace.runExe().status, 42, `${profile}`);
        }
    },

    zeo_source_helper_bootstraps_without_its_native_counterpart(context) {
        const workspace = context.workspace();
        const manifest = workspace.write(
            "package.toml",
            `manifest-version = 1
[package]
name = 'bootstrap'
version = '0.1.0'
source-root = 'src'
[targets.app]
kind = 'executable'
root-module = 'app'
`,
        );
        workspace.write(
            "src/app/main.zeo",
            "use ascii; fn main() -> i32 { const bytes = [b'4', b'2']; if ascii.digits(bytes) { return 42; } return 1; }",
        );
        workspace.write(
            "src/ascii/ascii.zeo",
            "pub fn digits(bytes: [u8; 2]) -> bool { var i: usize = 0; while i < 2 { if bytes[i] < b'0' || bytes[i] > b'9' { return false; } i = i + 1; } return true; }",
        );
        const built = workspace.buildProgram(manifest);
        succeed(built);
        assert.equal(workspace.runExe().status, 42);

        const output = workspace.path("emitted");
        const emitted = context.zeo(["emit-c", manifest, "-o", output]);
        succeed(emitted);
        const code = readdirSync(output, { withFileTypes: true })
            .filter(entry => entry.isFile()).map(entry => read(join(output, entry.name))).join("");
        assert.ok(code.includes("ascii.zeo"));
        assert.ok(!code.includes("zeo_text_valid("));

        workspace.write(
            "src/ascii/ascii.zeo",
            "pub fn digits(bytes: [u8; 2]) -> bool { return false; }",
        );
        const rebuilt = workspace.buildProgram(manifest);
        succeed(rebuilt);
        assert.equal(workspace.runExe().status, 1);
    },

    rejects_invalid_floating_literals_and_implicit_conversions(context) {
        const workspace = context.workspace();
        for (const [body, expected] of [
            [
                "const x: f32 = 340282346638528859811704183484516925441.0;",
                "outside f32 finite range",
            ],
            ["const x: f32 = 1e100;", "outside f32 finite range"],
            ["const x: f64 = 1e309;", "outside f64 finite range"],
            ["const x: f32 = 1e_2;", "malformed floating literal"],
            [
                "const x: f64 = 1.0; const y: f32 = x;",
                "expected f32, found f64",
            ],
            ["const x = 1; const y: f32 = x;", "expected f32, found i32"],
            ["const x: u8 = 1.0;", "expected u8, found f64"],
            [
                "const x = intrinsic.num.to_bits(1);",
                "to_bits requires f32 or f64",
            ],
            [
                "const x = intrinsic.num.from_bits(f32, 0x8000000000000000);",
                "outside u32 range",
            ],
        ]) {
            const source = workspace.source(`use intrinsic; fn main() -> i32 { ${body} return 0; }`);
            const output = context.zeo(["emit-c", source, "-o", workspace.path("invalid.c")]);
            reject(output);
            assert.ok(output.stderr.includes(expected), describe(output));
        }
    },

    establishes_float_state_at_function_entry_for_runtime_inputs(context) {
        const workspace = context.workspace();
        const source = workspace.source(
            `fn inner_add(a: f32, b: f32) -> f32 { return a + b; }
        export C fn add_single(a: f32, b: f32) -> f32 { return inner_add(a, b); }
        export C fn add_double(a: f64, b: f64) -> f64 { return a + b; }
        fn main() -> i32 { return 0; }`,
        );
        const generated = workspace.path("generated.c");
        const output = context.zeo(["emit-c", source, "-o", generated]);
        succeed(output);
        const code = read(generated);
        const exported = workspace.write(
            "exported.c",
            `#define main zeo_test_entry
#include "generated.c"
`,
        );
        const driver = workspace.write(
            "driver.c",
            `
        #include <inttypes.h>
        #include <stdio.h>
        #include <string.h>
        ${POISON_FP}
        float add_single(float, float);
        double add_double(double, double);
        int main(int argc, char **argv) {
            if (argc != 5) return 2;
            uint64_t a = strtoull(argv[2], NULL, 10), b = strtoull(argv[3], NULL, 10), bits;
            poison_fp(strcmp(argv[4], "toward-zero") == 0 ? FE_TOWARDZERO : FE_UPWARD);
            if (argv[1][0] == 's') {
                uint32_t aa = (uint32_t)a, bb = (uint32_t)b, result;
                float x, y, z; memcpy(&x, &aa, 4); memcpy(&y, &bb, 4);
                z = add_single(x, y); memcpy(&result, &z, 4); bits = result;
            } else {
                double x, y, z; memcpy(&x, &a, 8); memcpy(&y, &b, 8);
                z = add_double(x, y); memcpy(&bits, &z, 8);
            }
            printf("%" PRIu64 "\\n", bits); return 0;
        }
    `,
        );
        for (const optimized of [false, true]) {
            const build =
                workspace.compileFloatDriver([driver, exported], optimized);
            succeed(build);
            for (const [ty, a, b, expected] of [
                ["s", 0x4b80_0000n, 0x3f80_0000n, 0x4b80_0000n],
                ["s", 1, 0, 1],
                ["s", 0x0080_0001, 0x8080_0000, 1],
                ["s", 0x8000_0000, 0x8000_0000, 0x8000_0000],
                [
                    "d",
                    0x4340_0000_0000_0000n,
                    0x3ff0_0000_0000_0000n,
                    0x4340_0000_0000_0000n,
                ],
                [
                    "d",
                    0x4340_0000_0000_0000n,
                    0x4008_0000_0000_0000n,
                    0x4340_0000_0000_0002n,
                ],
                ["d", 1, 0, 1],
                ["d", 0x0010_0000_0000_0001n, 0x8010_0000_0000_0000n, 1],
                [
                    "d",
                    0x8000_0000_0000_0000n,
                    0x8000_0000_0000_0000n,
                    0x8000_0000_0000_0000n,
                ],
            ] as const) {
                for (const rounding of ["upward", "toward-zero"]) {
                    const result = context.run(workspace.executable(), [ty, a.toString(), b.toString(), rounding]);
                    succeed(result);
                    assert.equal(result.stdout.trim(), expected.toString(), `optimized=${optimized}, rounding=${rounding}, ${ty} ${a.toString(16)} + ${b.toString(16)}`);
                }
            }
        }
        // State setup belongs at boundary entries (export C fn / main), not internal helpers.
        let [runtimePreamble, bodies] = splitOnce(code, "#line ");
        assert.ok(!runtimePreamble.includes("zeo_float_environment();"));
        assert.equal(bodies.split("zeo_float_environment();").length - 1, 3);
    },

    rejects_c_targets_and_modes_without_strict_float_support(context) {
        const workspace = context.workspace();
        const source = workspace
            .source("fn main() -> i32 { const x: f32 = 0.1; if x > 0.0 { return 42; } return 0; }");
        const generated = workspace.path("generated.c");
        const output = context.zeo(["emit-c", source, "-o", generated]);
        succeed(output);
        for (const [prefix, expected] of [
            [
                `#include <stdio.h>
#include <stdlib.h>
#include <stdint.h>
#include <stdbool.h>
#include <limits.h>
#include <float.h>
#include <fenv.h>
#include <string.h>
#include <math.h>
#undef __x86_64__
#undef _M_X64
#undef __aarch64__
#undef _M_ARM64
#undef __wasm__
#undef __wasm32__
`,
                "strict floating-point support requires a validated target",
            ],
            ["#define __FAST_MATH__ 1\n", "requires fast-math"],
            ["#define _M_FP_FAST 1\n", "requires fast-math"],
            ["#define _M_FP_CONTRACT 1\n", "requires fast-math"],
        ]) {
            const driver =
                workspace.write("driver.c", `${prefix}
#include "generated.c"
`);
            const build = workspace.compileFloatDriver(driver, true);
            const messages = `${build.stdout}${build.stderr}`;
            reject(build);
            assert.ok(messages.includes(expected), `${messages}`);
        }
    },

    converts_integer_values_explicitly_across_logical_widths(context) {
        const workspace = context.workspace();
        const source = workspace.source(
            `fn convert(a: i128, b: u128) -> bool {
        const small = intrinsic.num.exact(i7, a);
        var positive: i32 = 42;
        return intrinsic.num.is_ok(small) && intrinsic.num.value_or(small, 0) == -64
            && !intrinsic.num.is_ok(intrinsic.num.exact(u7, a))
            && !intrinsic.num.is_ok(intrinsic.num.exact(i64, b))
            && intrinsic.num.assert_exact(i128, intrinsic.num.assert_exact(i8, a)) == a
            && intrinsic.num.truncate(u8, a) == 192
            && intrinsic.num.truncate(i8, b) == -1
            && intrinsic.num.assert_exact(u32, positive) == 42
            && intrinsic.num.assert_exact(u128, intrinsic.num.assert_exact(u64, b)) == b;
    } fn main() -> i32 { if convert(-64, 18446744073709551615) { return 42; } return 1; }`,
        );
        for (const checks of ["on", "off"]) {
            const build = context.zeo(["build", source, "-o", workspace.executable(), "--runtime-checks", checks, "--no-cache"]);
            succeed(build);
            assert.equal(workspace.runExe().status, 42);
        }
    },

    converts_floats_with_explicit_rounding_and_range_errors(context) {
        const workspace = context.workspace();
        const source = workspace.source(
            `fn convert(x: f64, large: u128) -> bool {
        const narrowed = intrinsic.num.exact(f32, x);
        const rounded = intrinsic.num.round(f32, x, intrinsic.num.nearest_even);
        const nan: f64 = 0.0 / 0.0;
        const infinity: f64 = 1.0 / 0.0;
        const negative_zero: f64 = -0.0;
        return !intrinsic.num.is_ok(narrowed) && intrinsic.num.is_ok(rounded)
            && intrinsic.num.value_or(rounded, 0.0) == 0.1
            && intrinsic.num.value_or(intrinsic.num.round(i8, -1.5, intrinsic.num.nearest_even), 0) == -2
            && intrinsic.num.value_or(intrinsic.num.round(i8, 2.5, intrinsic.num.nearest_even), 0) == 2
            && intrinsic.num.value_or(intrinsic.num.round(i8, -1.5, intrinsic.num.toward_zero), 0) == -1
            && intrinsic.num.value_or(intrinsic.num.round(i8, -1.5, intrinsic.num.toward_positive), 0) == -1
            && intrinsic.num.value_or(intrinsic.num.round(i8, -1.5, intrinsic.num.toward_negative), 0) == -2
            && !intrinsic.num.is_ok(intrinsic.num.round(u8, -1.0, intrinsic.num.nearest_even))
            && !intrinsic.num.is_ok(intrinsic.num.round(i128, infinity, intrinsic.num.nearest_even))
            && !intrinsic.num.is_ok(intrinsic.num.exact(f64, nan))
            && !intrinsic.num.is_ok(intrinsic.num.round(i8, nan, intrinsic.num.toward_zero))
            && !intrinsic.num.is_ok(intrinsic.num.round(i8, 127.5, intrinsic.num.nearest_even))
            && intrinsic.num.signbit(intrinsic.num.assert_exact(f32, negative_zero))
            && intrinsic.num.is_ok(intrinsic.num.exact(f64, large))
            && intrinsic.num.assert_exact(u128, intrinsic.num.assert_exact(f64, large)) == large;
    } fn main() -> i32 { if convert(0.1, 18446744073709551616) { return 42; } return 1; }`,
        );
        for (const profile of ["debug", "shipping"]) {
            const build = context.zeo(["build", source, "-o", workspace.executable(), "--profile", profile, "--no-cache"]);
            succeed(build);
            assert.equal(workspace.runExe().status, 42);
        }
    },

    converts_original_exact_literals_before_contextual_rounding(context) {
        const workspace = context.workspace();
        const source = workspace.source(`fn main() -> i32 {
        const rounded: f32 = 0.1;
        if intrinsic.num.is_ok(intrinsic.num.exact(f32, 0.1)) || intrinsic.num.is_ok(intrinsic.num.exact(f64, 0.1)) || intrinsic.num.is_ok(intrinsic.num.exact(f64, -(0.1))) { return 1; }
        if !intrinsic.num.is_ok(intrinsic.num.exact(f64, rounded)) { return 2; }
        if intrinsic.num.is_ok(intrinsic.num.exact(f64, 9007199254740993)) { return 3; }
        if intrinsic.num.assert_exact(u128, 340282366920938463463374607431768211455) != 340282366920938463463374607431768211455 { return 4; }
        if intrinsic.num.truncate(u8, 0x100000000000000000000000000000000ff) != 255 { return 5; }
        if intrinsic.num.is_ok(intrinsic.num.exact(i8, 127.000000000000000000000000000001)) { return 6; }
        if intrinsic.num.value_or(intrinsic.num.round(i8, 2.500000000000000000000000000001, intrinsic.num.nearest_even), 0) != 3 { return 7; }
        if !intrinsic.num.is_inf(intrinsic.num.value_or(intrinsic.num.round(f32, 1e100, intrinsic.num.nearest_even), 0.0)) { return 8; }
        if intrinsic.num.value_or(intrinsic.num.round(f64, 1e-99999999999999999999, intrinsic.num.toward_positive), 0.0) != 4.9406564584124654e-324 { return 9; }
        if !intrinsic.num.signbit(intrinsic.num.assert_exact(f32, -0.0)) { return 10; }
        return 42;
    }`);
        const build = workspace.buildProgram(source);
        succeed(build);
        assert.equal(workspace.runExe().status, 42);
    },

    executes_numeric_conversions_with_runtime_inputs(context) {
        const workspace = context.workspace();
        const source = workspace.source("pub fn wide(x: u128, floor: bool) -> f32 { if floor { return intrinsic.num.value_or(intrinsic.num.round(f32, x, intrinsic.num.toward_zero), 0.0); } return intrinsic.num.value_or(intrinsic.num.round(f32, x, intrinsic.num.nearest_even), 0.0); } pub fn narrow(x: f64) -> i32 { return intrinsic.num.value_or(intrinsic.num.round(i32, x, intrinsic.num.nearest_even), -1); } fn main() -> i32 { return 0; }");
        const generated = workspace.path("generated.c");
        const emit = context.zeo(["emit-c", source, "-o", generated]);
        succeed(emit);
        const code = read(generated);
        const wide = cSymbol(code, "float ");
        const narrow = cSymbol(code, "int32_t ", "(double ");
        const driver = workspace.write("driver.c", `
        #define main zeo_test_entry
        #include "generated.c"
        #undef main
        #include <inttypes.h>
        int main(int argc, char **argv) {
            if (argc != 5) return 2;
            uint64_t hi = strtoull(argv[3], NULL, 10), lo = strtoull(argv[4], NULL, 10);
            if (argv[1][0] == 'w') {
                zeo_wide x = {lo, hi}; float value = ${wide}(x, argv[2][0] == '1');
                uint32_t bits; memcpy(&bits, &value, 4); printf("%" PRIu32 "\\n", bits);
            } else { double value; memcpy(&value, &lo, 8); printf("%" PRId32 "\\n", ${narrow}(value)); }
            return 0;
        }
    `);
        for (const optimized of [false, true]) {
            const build = workspace.compileFloatDriver(driver, optimized);
            succeed(build);
            for (const [mode, floor, high, low, expected] of [
                ["w", "0", 0x8000_0080_0000_0000n, 1n, "2130706433"],
                ["w", "0", ((1n << 64n) - 1n), ((1n << 64n) - 1n), "2139095040"],
                ["w", "1", ((1n << 64n) - 1n), ((1n << 64n) - 1n), "2139095039"],
                ["n", "0", 0, f64Bits(2.5), "2"],
                ["n", "0", 0, f64Bits(3.5), "4"],
                ["n", "0", 0, f64Bits(-1.5), "-2"],
                ["n", "0", 0, f64Bits(NaN), "-1"],
                ["n", "0", 0, f64Bits(Infinity), "-1"],
                ["n", "0", 0, f64Bits(2_147_483_648), "-1"],
            ] as const) {
                const result = context.run(workspace.executable(), [mode, floor, high.toString(), low.toString()]);
                succeed(result);
                assert.equal(result.stdout.trim(), expected, `${mode} ${high} ${low}`);
            }
        }
    },

    converts_all_integer_widths_without_losing_sign_or_range(context) {
        const workspace = context.workspace();
        let program = "";
        const calls: string[] = [];
        for (let bits = 1; bits <= 128; bits++) {
            const unsignedMax = (1n << BigInt(bits)) - 1n;
            const sign = 1n << BigInt(bits - 1);
            program += `fn width_${bits}(a: u128, b: i128) -> bool {
            const u = intrinsic.num.exact(u${bits}, a); const s = intrinsic.num.exact(i${bits}, b);
            return intrinsic.num.is_ok(u) && intrinsic.num.is_ok(s)
                && intrinsic.num.assert_exact(u128, intrinsic.num.value_or(u, 0)) == a
                && intrinsic.num.assert_exact(i128, intrinsic.num.value_or(s, 0)) == b
                && !intrinsic.num.is_ok(intrinsic.num.exact(u${bits}, b))
                && !intrinsic.num.is_ok(intrinsic.num.exact(i${bits}, ${sign}))
                && intrinsic.num.truncate(i${bits}, a) == -1;
        }
`;
            calls.push(`if !width_${bits}(${unsignedMax}, -${sign}) { return 1; }
`);
        }
        const source = `${program}fn main() -> i32 { ${calls.join("")} return 42; }`;
        const build = workspace.buildProgram(workspace.source(source));
        succeed(build);
        assert.equal(workspace.runExe().status, 42);
    },

    preserves_asserted_conversion_failures_and_rejects_invalid_conversion_requests(context) {
        const workspace = context.workspace();
        for (const body of [
            "const n: i128 = 256; const x = intrinsic.num.assert_exact(u8, n);",
            "var n: i32 = -1; const x = intrinsic.num.assert_exact(u32, n);",
            "const x = intrinsic.num.assert_exact(f32, 0.1);",
        ]) {
            const source = workspace.source(`fn main() -> i32 { ${body} return 0; }`);
            const build = context.zeo(["build", source, "-o", workspace.executable(), "--runtime-checks", "off"]);
            succeed(build);
            expectPanic(workspace.runExe(), "numeric conversion failed");
        }
        for (const [body, expected] of [
            [
                "const x = intrinsic.num.exact(bool, 1);",
                "numeric conversion destination",
            ],
            [
                "const x = intrinsic.num.truncate(i32, 1.0);",
                "truncate requires integer",
            ],
            ["const x = intrinsic.num.round(i32, 1.0);", "explicit mode"],
            [
                "const x = intrinsic.num.round(i32, 1.0, intrinsic.num.unknown);",
                "unknown rounding mode",
            ],
            [
                "const x = intrinsic.num.exact(u8, 1__0);",
                "malformed numeric literal",
            ],
            [
                "const x = intrinsic.num.exact(u8, 1e+);",
                "malformed numeric literal",
            ],
            [
                "const x: i64 = 1; const y: i8 = x;",
                "expected i8, found i64",
            ],
        ]) {
            const source = workspace.source(`fn main() -> i32 { ${body} return 0; }`);
            const result = context.zeo(["emit-c", source, "-o", workspace.path("invalid.c")]);
            reject(result);
            assert.ok(result.stderr.includes(expected), describe(result));
        }
    },

    preserves_exact_ieee_bits_in_static_float_initializers(context) {
        const workspace = context.workspace();
        const source = workspace.source(
            `
struct StaticFloats {
    neg_zero32: f32,
    neg_zero64: f64,
    subnormal32: f32,
    subnormal64: f64,
    exact64: f64,
}
static FLOATS: StaticFloats = StaticFloats {
    neg_zero32: -0.0,
    neg_zero64: -0.0,
    subnormal32: intrinsic.num.from_bits(f32, 0x0000_0001),
    subnormal64: intrinsic.num.from_bits(f64, 0x0000_0000_0000_0001),
    exact64: intrinsic.num.from_bits(f64, 0x3ff0_0000_0000_0001),
};
fn main() -> i32 {
    if intrinsic.num.to_bits(FLOATS.neg_zero32) != 0x8000_0000 { return 1; }
    if intrinsic.num.to_bits(FLOATS.neg_zero64) != 0x8000_0000_0000_0000 { return 2; }
    if intrinsic.num.to_bits(FLOATS.subnormal32) != 0x0000_0001 { return 3; }
    if intrinsic.num.to_bits(FLOATS.subnormal64) != 0x0000_0000_0000_0001 { return 4; }
    if intrinsic.num.to_bits(FLOATS.exact64) != 0x3ff0_0000_0000_0001 { return 5; }
    return 0;
}
`,
        );
        const emit = context.zeo(["emit-c", source, "-o", workspace.path("out.c")]);
        succeed(emit);
        const cCode = read(workspace.path("out.c"));
        assert.ok(cCode.includes("-0x0p+0f") && cCode.includes("-0x0p+0"), `expected bit-preserving hex floats in C:
${cCode}`);
        const build = workspace.buildProgram(source);
        succeed(build);
        assert.equal(workspace.runExe().status, 0);
    },

    internal_float_functions_and_async_polls_skip_float_environment_reset(context) {
        const workspace = context.workspace();
        const source = workspace.source(
            `
        fn helper_f32(a: f32, b: f32) -> f32 { return a * b + 1.0; }
        fn helper_f64(a: f64, b: f64) -> f64 { return (a - b) / 2.0; }
        async fn compute_async(a: f32, b: f32) -> f32 {
            await intrinsic.task.suspend();
            return helper_f32(a, b);
        }
        fn main() -> i32 {
            var slot = intrinsic.task.storage(compute_async);
            var running = intrinsic.task.start(&mut slot, compute_async(2.0, 3.0));
            const out = intrinsic.task.run(move running);
            if out == 7.0 && helper_f64(10.0, 2.0) == 4.0 { return 42; }
            return 1;
        }
        `,
        );
        const generated = workspace.path("generated.c");
        const output = context.zeo(["emit-c", source, "-o", generated]);
        succeed(output);
        const code = read(generated);
        let [_, bodies] = splitOnce(code, "#line ");
        assert.equal(bodies.split("zeo_float_environment();").length - 1, 1, `expected only main() boundary reset in emitted bodies:
${bodies}`);
        assert.ok(bodies.includes("int main(void) { zeo_float_environment();"));

        const built = workspace.buildProgram(source);
        succeed(built);
        assert.equal(workspace.runExe().status, 42);
    },

    restores_strict_float_environment_after_extern_c_and_threads(context) {
        const workspace = context.workspace();
        const manifest = workspace.write(
            "package.toml",
            `manifest-version = 1
native-sources = ["src/native/poison.c"]
[package]
name = 'float-boundaries'
version = '0.1.0'
source-root = 'src'
[c]
include-dirs = ["src/native"]
[targets.app]
kind = 'executable'
root-module = 'app'
`,
        );
        workspace.write(
            "src/native/poison.h",
            `float c_poison_and_call(float (*cb)(float), float x);
int c_poison_and_return(int x);
void c_poison_void(void);
`,
        );
        workspace.write(
            "src/native/poison.c",
            `
#include "poison.h"
${POISON_FP}
float c_poison_and_call(float (*cb)(float), float x) {
    poison_fp(FE_UPWARD);
    float out = cb(x);
    poison_fp(FE_UPWARD);
    return out;
}
int c_poison_and_return(int x) {
    poison_fp(FE_UPWARD);
    return x;
}
void c_poison_void(void) {
    poison_fp(FE_UPWARD);
}
`,
        );
        workspace.write(
            "src/math/math.zeo",
            `
        pub fn strict_check() -> bool {
            const n: f32 = 16777216.0;
            const tiny: f32 = 1.401298464324817e-45;
            const zero: f32 = 0.0;
            return n + 1.0 == n && intrinsic.num.to_bits(tiny * 1.5) == 2
                && intrinsic.num.is_inf(1.0 / zero);
        }
        pub fn add_one(x: f32) -> f32 { return x + 1.0; }
        `,
        );
        workspace.write(
            "src/app/main.zeo",
            `
        use math;
        extern C fn c_poison_and_call(cb: Callback<f32, f32>, x: f32) -> f32;
        extern C fn c_poison_and_return(x: i32) -> i32;
        extern C fn c_poison_void() -> void;
        export C fn cb_add(x: f32) -> f32 { return math.add_one(x); }
        fn tail_poison(x: i32) -> i32 {
            unsafe { tail return c_poison_and_return(x); }
        }
        async fn cpu_worker(ok_ptr: SendRawPtr) -> i32 {
            if !math.strict_check() { return 1; }
            return 42;
        }
        export C fn thread_worker(arg: RawPointer) -> i32 {
            if !math.strict_check() { return 1; }
            return 42;
        }
        fn main() -> i32 {
            unsafe {
                c_poison_void();
                if !math.strict_check() { return 1; }
                const r = c_poison_and_call(intrinsic.ffi.callback(cb_add), 16777216.0);
                if r != 16777216.0 || !math.strict_check() { return 2; }
                if tail_poison(7) != 7 || !math.strict_check() { return 3; }

                const send_null = intrinsic.thread.send_raw(intrinsic.mem.raw_from_addr(0));
                var executor = intrinsic.cpu.storage(cpu_worker);
                match intrinsic.cpu.start(&mut executor, cpu_worker(send_null)) {
                    Result.Ok(w) => {
                        const cpu_res = intrinsic.cpu.run(move w);
                        intrinsic.cpu.shutdown(&mut executor);
                        if cpu_res != 42 { return 4; }
                    }
                    Result.Err(f) => {
                        intrinsic.task.discard(move f);
                        intrinsic.cpu.shutdown(&mut executor);
                        return 5;
                    }
                }

                const t = intrinsic.sync.spawn_thread(intrinsic.ffi.callback(thread_worker), send_null);
                if intrinsic.sync.join_thread(move t) != 42 { return 6; }
            }
            return 42;
        }
        `,
        );
        for (const profile of ["debug", "iteration", "shipping"]) {
            const exe = workspace.executable();
            const build = context.zeo(["build", manifest, "-o", exe, "--profile", profile]);
            assert.ok(build.status === 0, `${profile}: ${build.stdout}${build.stderr}`);
            assert.equal(context.run(exe, []).status, 42, `${profile}`);
        }
    },

    supports_fast_float_mode_in_cli_manifest_and_cache(context) {
        const workspace = context.workspace();
        const source = workspace.source(
            `
        use intrinsic;
        fn dot_step(acc: f32, x: f32, y: f32) -> f32 {
            return acc + x * y;
        }
        fn main() -> i32 {
            const nan = intrinsic.num.from_bits(f32, 0x7fc00000);
            const inf = intrinsic.num.from_bits(f32, 0x7f800000);
            const neg_zero = intrinsic.num.from_bits(f32, 0x80000000);
            var acc: f32 = 1.0;
            acc = dot_step(acc, 2.0, 3.0);
            acc += 4.0;
            const neg = -acc;
            if neg != -11.0 { return 1; }
            if !intrinsic.num.is_nan(nan) || !intrinsic.num.is_inf(inf) || !intrinsic.num.signbit(neg_zero) {
                return 2;
            }
            if intrinsic.num.to_bits(intrinsic.num.from_bits(f32, 0x3f800000)) != 0x3f800000 {
                return 3;
            }
            if intrinsic.num.fma(2.0, 3.0, 4.0) != 10.0 {
                return 4;
            }
            return 42;
        }
        `,
        );
        const fastC = workspace.path("fast.c");
        const emit = context.zeo(["emit-c", source, "-o", fastC, "--profile", "iteration", "--float-mode", "fast"]);
        succeed(emit);
        const fastCode = read(fastC);
        assert.ok(fastCode.includes("#define ZEO_FLOAT_FAST 1"));
        assert.ok(!fastCode.includes("zeo_float_environment("));
        assert.ok(!fastCode.includes("zeo_f32_binary("));

        const cache = workspace.path("cache");
        const exe = workspace.executable();
        const strictBuild = context.zeo(["build", source, "-o", exe, "--cache-dir", cache, "--profile", "iteration", "--float-mode", "strict", "--explain"]);
        succeed(strictBuild);
        assert.ok(strictBuild.stderr.includes("float-mode=strict"));
        assert.equal(workspace.runExe().status, 42);

        const fastBuild = context.zeo(["build", source, "-o", exe, "--cache-dir", cache, "--profile", "iteration", "--float-mode", "fast", "--explain"]);
        succeed(fastBuild);
        const fastExplain = fastBuild.stderr;
        assert.ok(fastExplain.includes("float-mode=fast"), `${fastExplain}`);
        assert.ok(fastExplain.includes("object /input.zeo: compiled;"), `${fastExplain}`);
        assert.equal(workspace.runExe().status, 42);

        const manifest = workspace.write(
            "package.toml",
            `manifest-version = 1
[package]
name = 'fast-fp-pkg'
version = '0.1.0'
source-root = 'src'
[profiles.iteration]
float-mode = 'fast'
[targets.app]
kind = 'executable'
root-module = 'app'
`,
        );
        workspace.write(
            "src/app/main.zeo",
            "fn sum(a: f64, b: f64) -> f64 { return a + b * 2.0; } fn main() -> i32 { if sum(1.0, 20.5) == 42.0 { return 42; } return 1; }",
        );
        const pkgBuild = context.zeo(["build", manifest, "-o", exe, "--explain"]);
        succeed(pkgBuild);
        assert.ok(pkgBuild.stderr.includes("float-mode=fast"));
        assert.equal(workspace.runExe().status, 42);

        const invalid = context.zeo(["build", source, "-o", exe, "--float-mode", "relaxed"]);
        reject(invalid);
        assert.ok(invalid.stderr.includes("unsupported float-mode"), JSON.stringify(invalid));
    },
};
