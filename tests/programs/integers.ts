import assert from "node:assert/strict";
import { readdirSync } from "node:fs";
import { join } from "node:path";
import { cCompiler, cSymbol, describe, expectPanic, isMsvc, read, reject, rejectWithDiagnostic, splitOnce, succeed, write, type Suite } from "./support.ts";

export const cases: Suite = {
    executes_native_integer_operations(context) {
        const workspace = context.workspace();
        let program = "";
        const calls: string[] = [];
        for (const type of ["i8", "u8", "i16", "u16", "i32", "u32", "i64", "u64"]) {
            program += `fn check_${type}(a: ${type}, b: ${type}) -> bool {
            return a + b == 9 && a - b == 5 && a * b == 14 && a / b == 3 && a % b == 1
                && (a << b) == 28 && (a >> b) == 1 && (a & b) == 2 && (a | b) == 7
                && (a ^ b) == 5 && ~~a == a && 1 + 2 * 3 == a;
        }
`;
            calls.push(`check_${type}(7, 2)`);
        }
        program += "fn main() -> i32 {\n";
        for (const call of calls) program += `if !(${call}) { return 1; }\n`;
        program += "return 42; }";
        const source = workspace.source(program);
        const build = workspace.buildProgram(source);
        succeed(build);
        assert.equal(workspace.runExe().status, 42);
    },

    executes_explicit_integer_alternatives_across_profiles(context) {
        const workspace = context.workspace();
        const source = workspace.source(
            `fn edges(a: i64, b: u64, minimum: i64) -> bool {
        const overflow = intrinsic.num.checked_add(a, 1);
        const valid = intrinsic.num.checked_sub(a, 1);
        return !intrinsic.num.is_ok(overflow) && intrinsic.num.value_or(overflow, 42) == 42
            && intrinsic.num.is_ok(valid) && intrinsic.num.value_or(valid, 0) == 9223372036854775806
            && intrinsic.num.wrapping_add(a, 1) == minimum
            && intrinsic.num.saturating_add(a, 1) == a
            && intrinsic.num.wrapping_add(b, 1) == 0 && intrinsic.num.saturating_add(b, 1) == b
            && intrinsic.num.wrapping_sub(b, b) == 0 && intrinsic.num.saturating_sub(0, 1) == -1
            && intrinsic.num.wrapping_mul(a, 2) == -2 && intrinsic.num.saturating_mul(a, 2) == a
            && intrinsic.num.wrapping_neg(minimum) == minimum && intrinsic.num.saturating_neg(minimum) == a
            && intrinsic.num.wrapping_div(minimum, -1) == minimum && intrinsic.num.saturating_div(minimum, -1) == a
            && intrinsic.num.is_ok(intrinsic.num.checked_rem(minimum, -1))
            && minimum % -1 == 0 && minimum >> 63 == -1
            && intrinsic.num.wrapping_shl(b, 1) == 18446744073709551614
            && intrinsic.num.saturating_shl(a, 1) == a;
    }
    fn signed(a: i8, count: u64) -> bool {
        return a < 0 && 0 > a && a <= 0 && 0 >= a && a != 0
            && a << 1 == -128 && a >> count == -1 && -a == 64 && ~a == 63
            && -7 / 2 == -3 && -7 % 2 == -1 && -3 >> 1 == -2
            && !intrinsic.num.is_ok(intrinsic.num.checked_shl(a, -1))
            && !intrinsic.num.is_ok(intrinsic.num.checked_shr(a, 8))
            && !intrinsic.num.is_ok(intrinsic.num.checked_div(a, 0))
            && intrinsic.num.saturating_sub(a, 100) == -128
            && intrinsic.num.saturating_mul(a, 3) == -128;
    }
    fn unsigned(a: u64) -> bool {
        return a / 3 == 6148914691236517205 && a >> 63 == 1
            && ~a == 0 && intrinsic.num.wrapping_mul(a, a) == 1;
    }
    fn main() -> i32 { if edges(9223372036854775807, 18446744073709551615, -9223372036854775808)
        && signed(-64, 7) && unsigned(18446744073709551615) { return 42; } return 1; }`,
        );
        for (const profile of ["debug", "iteration", "shipping"]) {
            const build = context.zeo(["build", source, "-o", workspace.executable(), "--profile", profile, "--no-cache"]);
            assert.ok(build.status === 0, `${profile}: ${build.stderr}`);
            assert.equal(workspace.runExe().status, 42, `${profile}`);
        }
    },

    checks_long_logical_chains_without_exhausting_the_compiler_stack(context) {
        const workspace = context.workspace();
        for (const operator of ["&&", "||"]) {
            const condition = Array<string>(100).fill("true").join(` ${operator} `);
            const source = workspace.source(`fn main() -> i32 { if ${condition} { return 42; } return 1; }`);
            const check = context.zeo(["check", source]);
            assert.ok(check.status === 0, `${operator}: ${check.stderr}`);
        }
    },

    guards_invalid_integer_operations_in_every_profile(context) {
        const cases = [
            [
                "i64",
                "a + b",
                "9223372036854775807",
                "1",
                "integer overflow",
            ],
            [
                "u64",
                "a + b",
                "18446744073709551615",
                "1",
                "integer overflow",
            ],
            ["u8", "a - b", "0", "1", "integer overflow"],
            ["i8", "a * b", "-128", "-1", "integer overflow"],
            [
                "i64",
                "a / b",
                "-9223372036854775808",
                "-1",
                "integer overflow",
            ],
            ["i32", "a / b", "7", "0", "division by zero"],
            ["u64", "a % b", "7", "0", "division by zero"],
            ["i64", "-a", "-9223372036854775808", "0", "integer overflow"],
            ["i8", "a << b", "-65", "1", "integer overflow"],
            ["u8", "a << b", "128", "1", "integer overflow"],
            ["i8", "a >> b", "-8", "-1", "invalid shift count"],
            ["u64", "a << b", "0", "64", "invalid shift count"],
            [
                "u8",
                "intrinsic.num.wrapping_shl(a, b)",
                "1",
                "8",
                "invalid shift count",
            ],
            [
                "i32",
                "intrinsic.num.saturating_div(a, b)",
                "1",
                "0",
                "division by zero",
            ],
        ];
        const workspace = context.workspace();
        for (const [ty, expression, a, b, reason] of cases) {
            const source = workspace.source(`fn edge(a: ${ty}, b: ${ty}) -> ${ty} { return ${expression}; } fn main() -> i32 { edge(${a}, ${b}); return 42; }`);
            for (const profile of ["debug", "iteration", "shipping"]) {
                const build = context.zeo(["build", source, "-o", workspace.executable(), "--profile", profile, "--no-cache"]);
                assert.equal(build.status, 0, `${ty} ${expression} ${profile}: ${describe(build)}`);
                const run = workspace.runExe();
                assert.equal(run.status, 101, `${ty} ${expression} ${profile}: ${describe(run)}`);
                assert.ok(run.stderr.includes(reason), describe(run));
            }
        }
    },

    infers_integer_values_independently_of_shift_counts(context) {
        const workspace = context.workspace();
        const source = workspace.source(
            `fn main() -> i32 {
        const count: u64 = 1;
        const x: u8 = 1 + (1 << count);
        const y: u8 = 1 + intrinsic.num.wrapping_shl(1, count);
        var result = intrinsic.num.checked_add(x, 1);
        result = intrinsic.num.checked_add(1, 1);
        const z: u8 = intrinsic.num.value_or(intrinsic.num.checked_add(1, 1), 0);
        if x == 3 && y == 3 && z == 2 && intrinsic.num.value_or(result, 0) == 2 { return 42; } return 1;
    }`,
        );
        const build = workspace.buildProgram(source);
        succeed(build);
        assert.equal(workspace.runExe().status, 42);
    },

    executes_emitted_integer_code_with_runtime_inputs(context) {
        const workspace = context.workspace();
        const generated = workspace.path("generated.c");
        for (const checks of ["on", "off"]) {
            const emit = context.zeo(["emit-c", "tests/fixtures/native_integer_edges.zeo", "-o", generated, "--runtime-checks", checks]);
            succeed(emit);
            // At the emit-c boundary, discover the emitted function's C name from its
            // public declaration rather than depending on the symbol hash algorithm.
            const code = read(generated);
            const operationSymbol = cSymbol(code, "int64_t ");
            const driver = workspace.write(
                "driver.c",
                `
        #define main zeo_test_entry
        #include "generated.c"
        #undef main
        #include <inttypes.h>
        int main(int argc, char **argv) {
            if (argc != 4) return 2;
            int32_t operation = (int32_t)strtol(argv[1], NULL, 10);
            int64_t a = strtoll(argv[2], NULL, 10);
            int64_t b = strtoll(argv[3], NULL, 10);
            printf("%" PRId64 "\\n", ${operationSymbol}(operation, a, b));
            return 0;
        }
`,
            );
            const compiler = cCompiler();
            for (const optimized of [false, true]) {
                const args = isMsvc(compiler)
                    ? ["/nologo", "/std:c11", "/TC", optimized ? "/O2" : "/Od",
                        `/Fo${workspace.path("driver.obj")}`, `/Fe${workspace.executable()}`]
                    : ["-std=c11", "-pedantic-errors", optimized ? "-O3" : "-O0", "-o", workspace.executable()];
                succeed(context.exec(compiler, [...args, driver], { cwd: workspace.directory }));
                for (const [inputs, expected] of [
                    [["0", "40", "2"], "42"],
                    [["0", "9223372036854775807", "1"], { panic: "integer overflow" }],
                    [["1", "-7", "2"], "-3"],
                    [["1", "-9223372036854775808", "-1"], { panic: "integer overflow" }],
                    [["1", "7", "0"], { panic: "division by zero" }],
                    [["2", "-9223372036854775808", "-1"], "0"],
                    [["3", "-1", "63"], "-9223372036854775808"],
                    [["3", "1", "63"], { panic: "integer overflow" }],
                    [["4", "-3", "1"], "-2"],
                    [["4", "1", "64"], { panic: "invalid shift count" }],
                    [["4", "1", "-1"], { panic: "invalid shift count" }],
                    [
                        ["5", "9223372036854775807", "1"],
                        "-9223372036854775808",
                    ],
                    [
                        ["6", "-9223372036854775808", "2"],
                        "-9223372036854775808",
                    ],
                    [["7", "9223372036854775807", "1"], "42"],
                ] as const) {
                    if (checks === "off" && typeof expected !== "string") {
                        continue;
                    }
                    const output = context.run(workspace.executable(), [...inputs]);
                    if (typeof expected === "string") {
                        succeed(output);
                        assert.equal(output.stdout.trim(), expected, JSON.stringify(inputs));
                    } else {
                        expectPanic(output, expected.panic);
                    }
                }
            }
        }
    },

    executes_every_logical_integer_width(context) {
        const workspace = context.workspace();
        let program = "";
        const calls: string[] = [];
        for (let bits = 1; bits <= 128; bits++) {
            const unsignedMax = (1n << BigInt(bits)) - 1n;
            const sign = 1n << BigInt(bits - 1);
            program += `fn unsigned_${bits}(a: u${bits}) -> bool {
            return intrinsic.num.wrapping_add(a, 1) == 0 && !intrinsic.num.is_ok(intrinsic.num.checked_add(a, 1))
                && intrinsic.num.saturating_add(a, 1) == a && a >> ${bits - 1} == 1;
        }
        fn signed_${bits}(a: i${bits}, b: i${bits}) -> bool {
            return a < 0 && a >> ${bits - 1} == -1 && intrinsic.num.wrapping_sub(b, -1) == a
                && !intrinsic.num.is_ok(intrinsic.num.checked_sub(b, -1)) && intrinsic.num.saturating_sub(b, -1) == b
                && intrinsic.num.wrapping_neg(a) == a;
        }
`;
            calls.push(`unsigned_${bits}(${unsignedMax}) && signed_${bits}(-${sign}, ${sign - 1n})`);
        }
        program += "fn main() -> i32 {\n";
        for (const call of calls) program += `if !(${call}) { return 1; }\n`;
        program += "return 42; }";
        const source = workspace.source(program);
        for (const checks of ["on", "off"]) {
            const build = context.zeo(["build", source, "-o", workspace.executable(), "--runtime-checks", checks, "--no-cache"]);
            succeed(build);
            assert.equal(workspace.runExe().status, 42);
        }
    },

    executes_host_index_types_with_target_layout_validation(context) {
        const workspace = context.workspace();
        const bits = ["ia32", "arm", "mips", "mipsel", "ppc"].includes(process.arch) ? 32n : 64n;
        const max = (1n << bits) - 1n;
        const min = -(1n << (bits - 1n));
        const source = workspace.source(`fn indices(a: usize, b: isize) -> bool {
        return intrinsic.num.wrapping_add(a, 1) == 0 && b < 0 && b >> ${bits - 1n} == -1;
    } fn main() -> i32 { if indices(${max}, ${min}) { return 42; } return 1; }`);
        const build = workspace.buildProgram(source);
        succeed(build);
        assert.equal(workspace.runExe().status, 42);
        const generated = workspace.path("indices.c");
        const emit = context.zeo(["emit-c", source, "-o", generated]);
        succeed(emit);
        // Emulate an incompatible target index representation at the C boundary.
        const driver = workspace.write("wrong-target.c", `#include <stdint.h>
#define uintptr_t uint8_t
#define intptr_t int8_t
#include "indices.c"
`);
        const compiler = cCompiler();
        const args = isMsvc(compiler)
            ? ["/nologo", "/std:c11", "/TC", "/c", `/Fo${workspace.path("wrong.obj")}`]
            : ["-std=c11", "-c", "-o", workspace.path("wrong.o")];
        const mismatch = context.exec(compiler, [...args, driver], { cwd: workspace.directory });
        reject(mismatch);
        const messages = `${mismatch.stdout}${mismatch.stderr}`;
        assert.ok(messages.includes("unsupported C target index width"), `${messages}`);
    },

    executes_wide_products_division_and_cross_limb_shifts(context) {
        const workspace = context.workspace();
        const source = workspace.source(`fn unsigned(a: u128, limb: u128, half: u128) -> bool {
        return a / 3 == 113427455640312821154458202477256070485 && a % 3 == 0
            && a / half == 1 && a % half == 170141183460469231731687303715884105726
            && limb * limb == 340282366920938463426481119284349108225
            && intrinsic.num.wrapping_mul(limb + 2, limb + 2) == 36893488147419103233
            && intrinsic.num.saturating_mul(a, 2) == a && !intrinsic.num.is_ok(intrinsic.num.checked_mul(a, 2))
            && (limb + 2) >> 64 == 1 && (limb + 2) >> 63 == 2
            && intrinsic.num.wrapping_shl(limb + 2, 64) == 18446744073709551616
            && (limb >> 63) << 64 == 18446744073709551616;
    }
    fn signed(a: i128, maximum: i128) -> bool {
        return a % -1 == 0 && !intrinsic.num.is_ok(intrinsic.num.checked_div(a, -1))
            && intrinsic.num.wrapping_div(a, -1) == a && intrinsic.num.saturating_div(a, -1) == maximum
            && intrinsic.num.saturating_mul(a, 2) == a && a / 2 == -85070591730234615865843651857942052864
            && -7 / 2 == -3 && -7 % 2 == -1 && a >> 127 == -1
            && !intrinsic.num.is_ok(intrinsic.num.checked_shl(a, 128)) && !intrinsic.num.is_ok(intrinsic.num.checked_shr(a, -1));
    }
    fn narrow(a: u7, count: u128) -> bool { return !intrinsic.num.is_ok(intrinsic.num.checked_shl(a, count)); }
    fn main() -> i32 {
        if unsigned(340282366920938463463374607431768211455, 18446744073709551615, 170141183460469231731687303715884105729)
            && signed(-170141183460469231731687303715884105728, 170141183460469231731687303715884105727)
            && narrow(1, 18446744073709551616) { return 42; } return 1;
    }`);
        for (const profile of ["debug", "iteration", "shipping"]) {
            const build = context.zeo(["build", source, "-o", workspace.executable(), "--profile", profile, "--no-cache"]);
            succeed(build);
            assert.equal(workspace.runExe().status, 42, `${profile}`);
        }
    },

    rejects_out_of_range_logical_integer_literals(context) {
        const workspace = context.workspace();
        for (const [ty, value] of [
            ["i1", "1"],
            ["u1", "2"],
            ["i7", "-65"],
            ["u24", "16777216"],
            ["i128", "170141183460469231731687303715884105728"],
            ["i128", "-170141183460469231731687303715884105729"],
            ["u128", "340282366920938463463374607431768211456"],
        ]) {
            const source = workspace.source(`fn main() -> i32 { const x: ${ty} = ${value}; return 0; }`);
            const result = context.zeo(["emit-c", source, "-o", workspace.path("invalid.c")]);
            reject(result);
            assert.ok(result.stderr.includes(`outside ${ty} range`), describe(result));
        }
    },

    configures_runtime_checks_independently_of_profiles(context) {
        const workspace = context.workspace();
        const source = workspace.source("fn main() -> i32 { const a: i32 = 40; return a + 2; }");
        for (const profile of ["debug", "iteration", "shipping"]) {
            for (const checks of ["off", "on"]) {
                const output = context.zeo(["build", source, "-o", workspace.executable(), "--profile", profile, "--runtime-checks", checks, "--explain"]);
                succeed(output);
                assert.ok(output.stderr
                        .includes(`runtime-checks=${checks}`));
                if (checks === "on") {
                    const reasons = output.stderr;
                    assert.ok(reasons.includes("profile changed"), `${reasons}`);
                    assert.ok(reasons.includes("object /input.zeo: compiled"), `${reasons}`);
                }
                assert.equal(workspace.runExe().status, 42);
            }
        }
    },

    emits_unchecked_arithmetic_without_implicit_guards(context) {
        const workspace = context.workspace();
        const source = workspace.source("fn main() -> i32 { const a: i64 = -7; const b: i128 = -7; if a / 2 != -3 || b / 2 != -3 { return 1; } return 42; }");
        const generated = workspace.path("unchecked.c");
        const output = context.zeo(["emit-c", source, "-o", generated, "--runtime-checks", "off"]);
        succeed(output);
        const code = read(generated);
        // The public emitted-C boundary must not call panic guards for ordinary
        // arithmetic, even before the downstream C optimizer runs.
        const [, bodies] = splitOnce(code, "#line ");
        assert.ok(!bodies.includes("require_number"), `${bodies}`);
    },

    emits_direct_unsigned_constant_shifts_and_truncations(context) {
        const workspace = context.workspace();
        const source = workspace.source(
            `fn main() -> i32 {
        const value: u32 = 0x12345678;
        var count: u32 = 8;
        const fixed = value >> 8;
        const dynamic = value >> count;
        const low = intrinsic.num.truncate(u8, value);
        if fixed != 0x123456 || dynamic != fixed || low != 0x78 { return 1; }
        return 42;
    }`,
        );
        const generated = workspace.path("direct.c");
        const emit = context.zeo(["emit-c", source, "-o", generated]);
        succeed(emit);
        const code = read(generated);
        const [, bodies] = splitOnce(code, "#line ");
        assert.ok(bodies.includes(" >> "), `${bodies}`);
        assert.equal(bodies.split("zeo_require_number(zeo_calculate").length - 1, 1);
        assert.ok(!bodies.includes("zeo_convert_integer"), `${bodies}`);
        const build = workspace.buildProgram(source);
        succeed(build);
        assert.equal(workspace.runExe().status, 42);
    },

    preserves_explicit_numeric_contracts_in_unchecked_builds(context) {
        const workspace = context.workspace();
        const source = workspace.source(`fn main() -> i32 {
        const a: i64 = -9223372036854775808;
        const b: i128 = -170141183460469231731687303715884105728;
        if a % -1 != 0 || b % -1 != 0 { return 1; }
        if a >> 63 != -1 || b >> 127 != -1 { return 2; }
        if intrinsic.num.is_ok(intrinsic.num.checked_div(a, 0)) || intrinsic.num.is_ok(intrinsic.num.checked_div(b, 0)) { return 3; }
        if intrinsic.num.is_ok(intrinsic.num.checked_shl(a, -1)) || intrinsic.num.is_ok(intrinsic.num.checked_shl(b, 128)) { return 4; }
        if intrinsic.num.wrapping_neg(a) != a || intrinsic.num.saturating_neg(b) != 170141183460469231731687303715884105727 { return 5; }
        const c: u128 = 18446744073709551616;
        if c * 2 != 36893488147419103232 || c / 2 != 9223372036854775808 { return 6; }
        return 42;
    }`);
        for (const profile of ["debug", "shipping"]) {
            const output = context.zeo(["build", source, "-o", workspace.executable(), "--profile", profile, "--runtime-checks", "off", "--no-cache"]);
            succeed(output);
            assert.equal(workspace.runExe().status, 42);
        }
        for (const [expression, reason] of [
            ["intrinsic.num.wrapping_div(7, 0)", "division by zero"],
            ["intrinsic.num.wrapping_shl(1, 32)", "invalid shift count"],
        ]) {
            const source = workspace.source(`fn main() -> i32 { return ${expression}; }`);
            const output = context.zeo(["build", source, "-o", workspace.executable(), "--runtime-checks", "off", "--no-cache"]);
            succeed(output);
            expectPanic(workspace.runExe(), reason);
        }
    },

    validates_runtime_check_configuration_and_cli_precedence(context) {
        const workspace = context.workspace();
        const base = `manifest-version = 1
[package]
name = 'sample'
version = '0.1.0'
source-root = 'src'
[targets.app]
kind = 'executable'
root-module = ''
`;
        workspace.write(
            "src/main.zeo",
            "fn main() -> i32 { const a: i32 = 40; return a + 2; }",
        );
        for (const [setting, overrideValue, guarded] of [
            [false, null, false],
            [false, "on", true],
            [true, "off", false],
        ] as const) {
            const manifest = workspace.write(
                "package.toml",
                `${base}[profiles.debug]
runtime-checks = ${setting}
`,
            );
            const outputDir = workspace.path(`c-${setting}-${guarded}`);
            const args = ["emit-c", manifest, "-o", outputDir];
            if (overrideValue !== null) args.push("--runtime-checks", overrideValue);
            succeed(context.zeo(args));
            const [generated] = readdirSync(outputDir);
            assert.ok(generated, "emit-c produced no C unit");
            const [, bodies] = splitOnce(read(join(outputDir, generated)), "#line ");
            assert.equal(bodies.includes("require_number"), guarded);
        }
        const manifest = workspace.write(
            "package.toml",
            `${base}[profiles.debug]
runtime-checks = 'off'
`,
        );
        rejectWithDiagnostic(workspace.buildProgram(manifest), "invalid or unsupported package manifest");
        const source = workspace.source("fn main() -> i32 { return true; }");
        for (const value of ["off", "invalid"]) {
            const output = context.zeo(["emit-c", source, "-o", workspace.path("invalid.c"), "--runtime-checks", value]);
            reject(output);
            const error = output.stderr;
            assert.ok(error.includes(value === "off" ? "expected i32" : "expects on or off"), `${error}`);
        }
    },

    loose_numeric_results_and_float_bits_preserve_values_and_types(context) {
        const workspace = context.workspace();
        const source = workspace.source(
            `fn roundtrip(a: u32, b: u64, n: i32) -> bool {
            const small = intrinsic.num.exact(u8, n);
            const overflow = intrinsic.num.checked_add(intrinsic.num.value_or(small, 0), 255);
            return intrinsic.num.is_ok(small) && intrinsic.num.value_or(small, 0) == 42
                && !intrinsic.num.is_ok(overflow) && intrinsic.num.value_or(overflow, 7) == 7
                && intrinsic.num.to_bits(intrinsic.num.from_bits(f32, a)) == a
                && intrinsic.num.to_bits(intrinsic.num.from_bits(f64, b)) == b;
        }
        fn main() -> i32 {
            if !roundtrip(0x80000000, 0x7ff8000000000042, 42) { return 1; }
            if !roundtrip(0x7fc00042, 0x8000000000000000, 42) { return 2; }
            return 42;
        }`,
        );
        const build = workspace.buildProgram(source);
        succeed(build);
        assert.equal(workspace.runExe().status, 42);
        for (const [expression, diagnostic] of [
            ["intrinsic.num.exact(bool, 42)", "numeric conversion destination required"],
            ["intrinsic.num.is_ok(3)", "expected a checked numeric result"],
            ["intrinsic.num.value_or(intrinsic.num.exact(u8, 1), true)", "expected u8, found bool"],
            ["intrinsic.num.to_bits(1)", "to_bits requires f32 or f64"],
            ["intrinsic.num.from_bits(i32, 0)", "from_bits destination must be f32 or f64"],
            ["intrinsic.num.from_bits(f32, 0x100000000)", "integer literal is outside u32 range"],
            ["intrinsic.num.from_bits(f64, true)", "expected u64, found bool"],
            ["intrinsic.num.from_bits(f64)", "from_bits expects f32 or f64 and its unsigned bits"],
        ]) {
            const source = workspace.source(`fn main() -> i32 { const x = ${expression}; return 0; }`);
            rejectWithDiagnostic(context.zeo(["check", source]), diagnostic);
        }
    },
};
