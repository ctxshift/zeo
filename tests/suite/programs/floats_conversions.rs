use crate::common::{self, Workspace};
use std::process::Command;

const POISON_FP: &str = r#"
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
    __asm__ __volatile__("msr fpcr, %0\n\tisb" : : "r" (fpcr) : "memory");
    __asm__ __volatile__("mrs %0, fpcr" : "=r" (fpcr));
#endif
    if ((fpcr & flush_to_zero) == 0) abort();
#endif
}
"#;

#[test]
fn executes_strict_floating_arithmetic_across_profiles() {
    let workspace = Workspace::new("zeo-programs");
    let source = workspace.source(
        "fn single(a: f32, b: f32) -> bool {
        const c: f32 = 0.1;
        return a + b == 3.5 && a - b == 0.5 && a * b == 3.0 && a / b > 1.3333
            && -a < 0.0 && c == 0.100000001490116119384765625;
    }
    fn double(a: f64, b: f64) -> bool {
        return a + b == 3.5 && a - b == 0.5 && a * b == 3.0 && a / b > 1.3333333333333;
    }
    fn main() -> i32 { if single(2.0, 1.5) && double(2.0, 1.5) { return 42; } return 1; }",
    );
    for profile in ["debug", "iteration", "shipping"] {
        let build = common::zeo_bin()
            .arg("build")
            .arg(&source)
            .arg("-o")
            .arg(workspace.executable())
            .args(["--profile", profile, "--no-cache"])
            .output()
            .unwrap();
        assert!(
            build.status.success(),
            "{}",
            String::from_utf8_lossy(&build.stderr)
        );
        assert_eq!(workspace.run_exe().code(), Some(42), "{profile}");
    }
}

#[test]
fn preserves_float_rounding_special_values_and_explicit_fma() {
    let workspace = Workspace::new("zeo-programs");
    let source = workspace.source("fn single(n: f32, tiny: f32, maximum: f32, a: f32, b: f32) -> bool {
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
    }");
    for (profile, checks) in [
        ("debug", "on"),
        ("iteration", "on"),
        ("shipping", "on"),
        ("shipping", "off"),
    ] {
        let build = common::zeo_bin()
            .arg("build")
            .arg(&source)
            .arg("-o")
            .arg(workspace.executable())
            .args([
                "--profile",
                profile,
                "--runtime-checks",
                checks,
                "--no-cache",
            ])
            .output()
            .unwrap();
        assert!(
            build.status.success(),
            "{}",
            String::from_utf8_lossy(&build.stderr)
        );
        assert_eq!(workspace.run_exe().code(), Some(42), "{profile}/{checks}");
    }
}

#[test]
fn preserves_exact_float_bits_across_profiles() {
    let workspace = Workspace::new("zeo-programs");
    let source = workspace.source(
        r"use intrinsic;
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
}",
    );
    for profile in ["debug", "iteration", "shipping"] {
        let build = common::zeo_bin()
            .arg("build")
            .arg(&source)
            .arg("-o")
            .arg(workspace.executable())
            .args(["--profile", profile, "--no-cache"])
            .output()
            .unwrap();
        assert!(
            build.status.success(),
            "{}",
            String::from_utf8_lossy(&build.stderr)
        );
        assert_eq!(workspace.run_exe().code(), Some(42), "{profile}");
    }
}

#[test]
fn zeo_source_helper_bootstraps_without_its_native_counterpart() {
    let workspace = Workspace::new("zeo-programs");
    let manifest = workspace.write_file(
        "package.toml",
        "manifest-version = 1\n[package]\nname = 'bootstrap'\nversion = '0.1.0'\nsource-root = 'src'\n[targets.app]\nkind = 'executable'\nroot-module = 'app'\n",
    );
    workspace.write_file(
        "src/app/main.zeo",
        "use ascii; fn main() -> i32 { const bytes = [b'4', b'2']; if ascii.digits(bytes) { return 42; } return 1; }",
    );
    workspace.write_file(
        "src/ascii/ascii.zeo",
        "pub fn digits(bytes: [u8; 2]) -> bool { var i: usize = 0; while i < 2 { if bytes[i] < b'0' || bytes[i] > b'9' { return false; } i = i + 1; } return true; }",
    );
    let built = workspace.build_program(&manifest);
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
    assert_eq!(workspace.run_exe().code(), Some(42));

    let output = workspace.0.join("emitted");
    let emitted = common::zeo_bin()
        .args(["emit-c"])
        .arg(&manifest)
        .arg("-o")
        .arg(&output)
        .output()
        .unwrap();
    assert!(
        emitted.status.success(),
        "{}",
        String::from_utf8_lossy(&emitted.stderr)
    );
    let code = std::fs::read_dir(output)
        .unwrap()
        .map(|entry| std::fs::read_to_string(entry.unwrap().path()).unwrap_or_default())
        .collect::<String>();
    assert!(code.contains("ascii.zeo"));
    assert!(!code.contains("zeo_text_valid("));

    workspace.write_file(
        "src/ascii/ascii.zeo",
        "pub fn digits(bytes: [u8; 2]) -> bool { return false; }",
    );
    let rebuilt = workspace.build_program(&manifest);
    assert!(
        rebuilt.status.success(),
        "{}",
        String::from_utf8_lossy(&rebuilt.stderr)
    );
    assert_eq!(workspace.run_exe().code(), Some(1));
}

#[test]
fn rejects_invalid_floating_literals_and_implicit_conversions() {
    let workspace = Workspace::new("zeo-programs");
    for (body, expected) in [
        (
            "const x: f32 = 340282346638528859811704183484516925441.0;",
            "outside f32 finite range",
        ),
        ("const x: f32 = 1e100;", "outside f32 finite range"),
        ("const x: f64 = 1e309;", "outside f64 finite range"),
        ("const x: f32 = 1e_2;", "malformed floating literal"),
        (
            "const x: f64 = 1.0; const y: f32 = x;",
            "expected f32, found f64",
        ),
        ("const x = 1; const y: f32 = x;", "expected f32, found i32"),
        ("const x: u8 = 1.0;", "expected u8, found f64"),
        (
            "const x = intrinsic.num.to_bits(1);",
            "to_bits requires f32 or f64",
        ),
        (
            "const x = intrinsic.num.from_bits(f32, 0x8000000000000000);",
            "outside u32 range",
        ),
    ] {
        let source = workspace.source(&format!(
            "use intrinsic; fn main() -> i32 {{ {body} return 0; }}"
        ));
        let output = common::zeo_bin()
            .arg("emit-c")
            .arg(source)
            .arg("-o")
            .arg(workspace.0.join("invalid.c"))
            .output()
            .unwrap();
        assert!(!output.status.success(), "{body}");
        assert!(
            String::from_utf8_lossy(&output.stderr).contains(expected),
            "{output:?}"
        );
    }
}

#[test]
fn establishes_float_state_at_function_entry_for_runtime_inputs() {
    let workspace = Workspace::new("zeo-programs");
    let source = workspace.source(
        r"fn inner_add(a: f32, b: f32) -> f32 { return a + b; }
        export C fn add_single(a: f32, b: f32) -> f32 { return inner_add(a, b); }
        export C fn add_double(a: f64, b: f64) -> f64 { return a + b; }
        fn main() -> i32 { return 0; }",
    );
    let generated = workspace.0.join("generated.c");
    let output = common::zeo_bin()
        .arg("emit-c")
        .arg(source)
        .arg("-o")
        .arg(&generated)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let code = std::fs::read_to_string(&generated).unwrap();
    let exported = workspace.write_file(
        "exported.c",
        "#define main zeo_test_entry\n#include \"generated.c\"\n",
    );
    let driver = workspace.write_file(
        "driver.c",
        &format!(
            r#"
        #include <inttypes.h>
        #include <stdio.h>
        #include <string.h>
        {POISON_FP}
        float add_single(float, float);
        double add_double(double, double);
        int main(int argc, char **argv) {{
            if (argc != 5) return 2;
            uint64_t a = strtoull(argv[2], NULL, 10), b = strtoull(argv[3], NULL, 10), bits;
            poison_fp(strcmp(argv[4], "toward-zero") == 0 ? FE_TOWARDZERO : FE_UPWARD);
            if (argv[1][0] == 's') {{
                uint32_t aa = (uint32_t)a, bb = (uint32_t)b, result;
                float x, y, z; memcpy(&x, &aa, 4); memcpy(&y, &bb, 4);
                z = add_single(x, y); memcpy(&result, &z, 4); bits = result;
            }} else {{
                double x, y, z; memcpy(&x, &a, 8); memcpy(&y, &b, 8);
                z = add_double(x, y); memcpy(&bits, &z, 8);
            }}
            printf("%" PRIu64 "\n", bits); return 0;
        }}
    "#,
        ),
    );
    for optimized in [false, true] {
        let build =
            super::compile_float_driver_sources(&workspace, &[&driver, &exported], optimized);
        assert!(build.status.success(), "{build:?}");
        for (ty, a, b, expected) in [
            ("s", 0x4b80_0000_u64, 0x3f80_0000_u64, 0x4b80_0000_u64),
            ("s", 1, 0, 1),
            ("s", 0x0080_0001, 0x8080_0000, 1),
            ("s", 0x8000_0000, 0x8000_0000, 0x8000_0000),
            (
                "d",
                0x4340_0000_0000_0000,
                0x3ff0_0000_0000_0000,
                0x4340_0000_0000_0000,
            ),
            (
                "d",
                0x4340_0000_0000_0000,
                0x4008_0000_0000_0000,
                0x4340_0000_0000_0002,
            ),
            ("d", 1, 0, 1),
            ("d", 0x0010_0000_0000_0001, 0x8010_0000_0000_0000, 1),
            (
                "d",
                0x8000_0000_0000_0000,
                0x8000_0000_0000_0000,
                0x8000_0000_0000_0000,
            ),
        ] {
            for rounding in ["upward", "toward-zero"] {
                let result = Command::new(workspace.executable())
                    .args([ty, &a.to_string(), &b.to_string(), rounding])
                    .output()
                    .unwrap();
                assert!(result.status.success(), "{result:?}");
                assert_eq!(
                    String::from_utf8_lossy(&result.stdout).trim(),
                    expected.to_string(),
                    "optimized={optimized}, rounding={rounding}, {ty} {a:#x} + {b:#x}"
                );
            }
        }
    }
    // State setup belongs at boundary entries (export C fn / main), not internal helpers.
    let (runtime_preamble, bodies) = code.split_once("#line ").unwrap();
    assert!(!runtime_preamble.contains("zeo_float_environment();"));
    assert_eq!(bodies.matches("zeo_float_environment();").count(), 3);
}

#[test]
fn rejects_c_targets_and_modes_without_strict_float_support() {
    let workspace = Workspace::new("zeo-programs");
    let source = workspace
        .source("fn main() -> i32 { const x: f32 = 0.1; if x > 0.0 { return 42; } return 0; }");
    let generated = workspace.0.join("generated.c");
    let output = common::zeo_bin()
        .arg("emit-c")
        .arg(source)
        .arg("-o")
        .arg(&generated)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    for (prefix, expected) in [
        (
            "#include <stdio.h>\n#include <stdlib.h>\n#include <stdint.h>\n#include <stdbool.h>\n#include <limits.h>\n#include <float.h>\n#include <fenv.h>\n#include <string.h>\n#include <math.h>\n#undef __x86_64__\n#undef _M_X64\n#undef __aarch64__\n#undef _M_ARM64\n#undef __wasm__\n#undef __wasm32__\n",
            "strict floating-point support requires a validated target",
        ),
        ("#define __FAST_MATH__ 1\n", "requires fast-math"),
        ("#define _M_FP_FAST 1\n", "requires fast-math"),
        ("#define _M_FP_CONTRACT 1\n", "requires fast-math"),
    ] {
        let driver =
            workspace.write_file("driver.c", &format!("{prefix}\n#include \"generated.c\"\n"));
        let build = super::compile_float_driver(&workspace, &driver, true);
        let messages = format!(
            "{}{}",
            String::from_utf8_lossy(&build.stdout),
            String::from_utf8_lossy(&build.stderr)
        );
        assert!(!build.status.success(), "{prefix}");
        assert!(messages.contains(expected), "{messages}");
    }
}

#[test]
fn converts_integer_values_explicitly_across_logical_widths() {
    let workspace = Workspace::new("zeo-programs");
    let source = workspace.source(
        "fn convert(a: i128, b: u128) -> bool {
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
    } fn main() -> i32 { if convert(-64, 18446744073709551615) { return 42; } return 1; }",
    );
    for checks in ["on", "off"] {
        let build = common::zeo_bin()
            .arg("build")
            .arg(&source)
            .arg("-o")
            .arg(workspace.executable())
            .args(["--runtime-checks", checks, "--no-cache"])
            .output()
            .unwrap();
        assert!(build.status.success(), "{build:?}");
        assert_eq!(workspace.run_exe().code(), Some(42));
    }
}

#[test]
fn converts_floats_with_explicit_rounding_and_range_errors() {
    let workspace = Workspace::new("zeo-programs");
    let source = workspace.source(
        "fn convert(x: f64, large: u128) -> bool {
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
    } fn main() -> i32 { if convert(0.1, 18446744073709551616) { return 42; } return 1; }",
    );
    for profile in ["debug", "shipping"] {
        let build = common::zeo_bin()
            .arg("build")
            .arg(&source)
            .arg("-o")
            .arg(workspace.executable())
            .args(["--profile", profile, "--no-cache"])
            .output()
            .unwrap();
        assert!(build.status.success(), "{build:?}");
        assert_eq!(workspace.run_exe().code(), Some(42));
    }
}

#[test]
fn converts_original_exact_literals_before_contextual_rounding() {
    let workspace = Workspace::new("zeo-programs");
    let source = workspace.source("fn main() -> i32 {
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
    }");
    let build = workspace.build_program(&source);
    assert!(build.status.success(), "{build:?}");
    assert_eq!(workspace.run_exe().code(), Some(42));
}

#[test]
fn executes_numeric_conversions_with_runtime_inputs() {
    let workspace = Workspace::new("zeo-programs");
    let source = workspace.source("pub fn wide(x: u128, floor: bool) -> f32 { if floor { return intrinsic.num.value_or(intrinsic.num.round(f32, x, intrinsic.num.toward_zero), 0.0); } return intrinsic.num.value_or(intrinsic.num.round(f32, x, intrinsic.num.nearest_even), 0.0); } pub fn narrow(x: f64) -> i32 { return intrinsic.num.value_or(intrinsic.num.round(i32, x, intrinsic.num.nearest_even), -1); } fn main() -> i32 { return 0; }");
    let generated = workspace.0.join("generated.c");
    let emit = common::zeo_bin()
        .arg("emit-c")
        .arg(source)
        .arg("-o")
        .arg(&generated)
        .output()
        .unwrap();
    assert!(emit.status.success(), "{emit:?}");
    let code = std::fs::read_to_string(&generated).unwrap();
    let wide = code
        .lines()
        .find_map(|line| {
            line.strip_prefix("float ")
                .filter(|rest| rest.contains('('))
        })
        .unwrap()
        .split('(')
        .next()
        .unwrap();
    let narrow = code
        .lines()
        .filter(|line| line.contains("(double "))
        .find_map(|line| {
            line.strip_prefix("int32_t ")
                .filter(|rest| rest.contains('('))
        })
        .unwrap()
        .split('(')
        .next()
        .unwrap();
    let driver = workspace.write_file("driver.c", &format!(r#"
        #define main zeo_test_entry
        #include "generated.c"
        #undef main
        #include <inttypes.h>
        int main(int argc, char **argv) {{
            if (argc != 5) return 2;
            uint64_t hi = strtoull(argv[3], NULL, 10), lo = strtoull(argv[4], NULL, 10);
            if (argv[1][0] == 'w') {{
                zeo_wide x = {{lo, hi}}; float value = {wide}(x, argv[2][0] == '1');
                uint32_t bits; memcpy(&bits, &value, 4); printf("%" PRIu32 "\n", bits);
            }} else {{ double value; memcpy(&value, &lo, 8); printf("%" PRId32 "\n", {narrow}(value)); }}
            return 0;
        }}
    "#));
    for optimized in [false, true] {
        let build = super::compile_float_driver(&workspace, &driver, optimized);
        assert!(build.status.success(), "{build:?}");
        for (mode, floor, high, low, expected) in [
            ("w", "0", 0x8000_0080_0000_0000_u64, 1_u64, "2130706433"),
            ("w", "0", u64::MAX, u64::MAX, "2139095040"),
            ("w", "1", u64::MAX, u64::MAX, "2139095039"),
            ("n", "0", 0, 2.5_f64.to_bits(), "2"),
            ("n", "0", 0, 3.5_f64.to_bits(), "4"),
            ("n", "0", 0, (-1.5_f64).to_bits(), "-2"),
            ("n", "0", 0, f64::NAN.to_bits(), "-1"),
            ("n", "0", 0, f64::INFINITY.to_bits(), "-1"),
            ("n", "0", 0, 2_147_483_648_f64.to_bits(), "-1"),
        ] {
            let result = Command::new(workspace.executable())
                .args([mode, floor, &high.to_string(), &low.to_string()])
                .output()
                .unwrap();
            assert!(result.status.success(), "{result:?}");
            assert_eq!(
                String::from_utf8_lossy(&result.stdout).trim(),
                expected,
                "{mode} {high} {low}"
            );
        }
    }
}

#[test]
fn converts_all_integer_widths_without_losing_sign_or_range() {
    use std::fmt::Write as _;
    let workspace = Workspace::new("zeo-programs");
    let mut source = String::new();
    let mut calls = Vec::new();
    for bits in 1..=128 {
        let unsigned_max = if bits == 128 {
            u128::MAX
        } else {
            (1_u128 << bits) - 1
        };
        let sign = 1_u128 << (bits - 1);
        let _ = writeln!(
            source,
            "fn width_{bits}(a: u128, b: i128) -> bool {{
            const u = intrinsic.num.exact(u{bits}, a); const s = intrinsic.num.exact(i{bits}, b);
            return intrinsic.num.is_ok(u) && intrinsic.num.is_ok(s)
                && intrinsic.num.assert_exact(u128, intrinsic.num.value_or(u, 0)) == a
                && intrinsic.num.assert_exact(i128, intrinsic.num.value_or(s, 0)) == b
                && !intrinsic.num.is_ok(intrinsic.num.exact(u{bits}, b))
                && !intrinsic.num.is_ok(intrinsic.num.exact(i{bits}, {sign}))
                && intrinsic.num.truncate(i{bits}, a) == -1;
        }}"
        );
        calls.push(format!(
            "if !width_{bits}({unsigned_max}, -{sign}) {{ return 1; }}\n"
        ));
    }
    let _ = write!(
        source,
        "fn main() -> i32 {{ {} return 42; }}",
        calls.join("")
    );
    let build = workspace.build_program(&workspace.source(&source));
    assert!(build.status.success(), "{build:?}");
    assert_eq!(workspace.run_exe().code(), Some(42));
}

#[test]
fn preserves_asserted_conversion_failures_and_rejects_invalid_conversion_requests() {
    let workspace = Workspace::new("zeo-programs");
    for body in [
        "const n: i128 = 256; const x = intrinsic.num.assert_exact(u8, n);",
        "var n: i32 = -1; const x = intrinsic.num.assert_exact(u32, n);",
        "const x = intrinsic.num.assert_exact(f32, 0.1);",
    ] {
        let source = workspace.source(&format!("fn main() -> i32 {{ {body} return 0; }}"));
        let build = common::zeo_bin()
            .arg("build")
            .arg(source)
            .arg("-o")
            .arg(workspace.executable())
            .args(["--runtime-checks", "off"])
            .output()
            .unwrap();
        assert!(build.status.success(), "{build:?}");
        assert_eq!(workspace.run_exe().code(), Some(101));
    }
    for (body, expected) in [
        (
            "const x = intrinsic.num.exact(bool, 1);",
            "numeric conversion destination",
        ),
        (
            "const x = intrinsic.num.truncate(i32, 1.0);",
            "truncate requires integer",
        ),
        ("const x = intrinsic.num.round(i32, 1.0);", "explicit mode"),
        (
            "const x = intrinsic.num.round(i32, 1.0, intrinsic.num.unknown);",
            "unknown rounding mode",
        ),
        (
            "const x = intrinsic.num.exact(u8, 1__0);",
            "malformed numeric literal",
        ),
        (
            "const x = intrinsic.num.exact(u8, 1e+);",
            "malformed numeric literal",
        ),
        (
            "const x: i64 = 1; const y: i8 = x;",
            "expected i8, found i64",
        ),
    ] {
        let source = workspace.source(&format!("fn main() -> i32 {{ {body} return 0; }}"));
        let result = common::zeo_bin()
            .arg("emit-c")
            .arg(source)
            .arg("-o")
            .arg(workspace.0.join("invalid.c"))
            .output()
            .unwrap();
        assert!(!result.status.success(), "{body}");
        assert!(
            String::from_utf8_lossy(&result.stderr).contains(expected),
            "{result:?}"
        );
    }
}

#[test]
fn preserves_exact_ieee_bits_in_static_float_initializers() {
    let workspace = Workspace::new("zeo-programs");
    let source = workspace.source(
        r"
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
",
    );
    let emit = common::zeo_bin()
        .arg("emit-c")
        .arg(&source)
        .arg("-o")
        .arg(workspace.0.join("out.c"))
        .output()
        .unwrap();
    assert!(
        emit.status.success(),
        "{}",
        String::from_utf8_lossy(&emit.stderr)
    );
    let c_code = std::fs::read_to_string(workspace.0.join("out.c")).unwrap();
    assert!(
        c_code.contains("-0x0p+0f") && c_code.contains("-0x0p+0"),
        "expected bit-preserving hex floats in C:\n{c_code}"
    );
    let build = workspace.build_program(&source);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run_exe().code(), Some(0));
}

#[test]
fn internal_float_functions_and_async_polls_skip_float_environment_reset() {
    let workspace = Workspace::new("zeo-programs");
    let source = workspace.source(
        r"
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
        ",
    );
    let generated = workspace.0.join("generated.c");
    let output = common::zeo_bin()
        .args(["emit-c"])
        .arg(&source)
        .arg("-o")
        .arg(&generated)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let code = std::fs::read_to_string(&generated).unwrap();
    let (_, bodies) = code.split_once("#line ").unwrap();
    assert_eq!(
        bodies.matches("zeo_float_environment();").count(),
        1,
        "expected only main() boundary reset in emitted bodies:\n{bodies}"
    );
    assert!(bodies.contains("int main(void) { zeo_float_environment();"));

    let built = workspace.build_program(&source);
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
    assert_eq!(workspace.run_exe().code(), Some(42));
}

#[test]
fn restores_strict_float_environment_after_extern_c_and_threads() {
    let workspace = Workspace::new("zeo-programs");
    let manifest = workspace.write_file(
        "package.toml",
        "manifest-version = 1\nnative-sources = [\"src/native/poison.c\"]\n[package]\nname = 'float-boundaries'\nversion = '0.1.0'\nsource-root = 'src'\n[c]\ninclude-dirs = [\"src/native\"]\n[targets.app]\nkind = 'executable'\nroot-module = 'app'\n",
    );
    workspace.write_file(
        "src/native/poison.h",
        "float c_poison_and_call(float (*cb)(float), float x);\nint c_poison_and_return(int x);\nvoid c_poison_void(void);\n",
    );
    workspace.write_file(
        "src/native/poison.c",
        &format!(
            r#"
#include "poison.h"
{POISON_FP}
float c_poison_and_call(float (*cb)(float), float x) {{
    poison_fp(FE_UPWARD);
    float out = cb(x);
    poison_fp(FE_UPWARD);
    return out;
}}
int c_poison_and_return(int x) {{
    poison_fp(FE_UPWARD);
    return x;
}}
void c_poison_void(void) {{
    poison_fp(FE_UPWARD);
}}
"#,
        ),
    );
    workspace.write_file(
        "src/math/math.zeo",
        r"
        pub fn strict_check() -> bool {
            const n: f32 = 16777216.0;
            const tiny: f32 = 1.401298464324817e-45;
            const zero: f32 = 0.0;
            return n + 1.0 == n && intrinsic.num.to_bits(tiny * 1.5) == 2
                && intrinsic.num.is_inf(1.0 / zero);
        }
        pub fn add_one(x: f32) -> f32 { return x + 1.0; }
        ",
    );
    workspace.write_file(
        "src/app/main.zeo",
        r"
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
        ",
    );
    for profile in ["debug", "iteration", "shipping"] {
        let exe = workspace.executable();
        let build = common::zeo_bin()
            .arg("build")
            .arg(&manifest)
            .arg("-o")
            .arg(&exe)
            .args(["--profile", profile])
            .output()
            .unwrap();
        assert!(
            build.status.success(),
            "{profile}: {}{}",
            String::from_utf8_lossy(&build.stdout),
            String::from_utf8_lossy(&build.stderr)
        );
        assert_eq!(
            Command::new(&exe).status().unwrap().code(),
            Some(42),
            "{profile}"
        );
    }
}

#[test]
fn supports_fast_float_mode_in_cli_manifest_and_cache() {
    let workspace = Workspace::new("zeo-programs");
    let source = workspace.source(
        r"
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
        ",
    );
    let fast_c = workspace.0.join("fast.c");
    let emit = common::zeo_bin()
        .args(["emit-c"])
        .arg(&source)
        .arg("-o")
        .arg(&fast_c)
        .args(["--profile", "iteration", "--float-mode", "fast"])
        .output()
        .unwrap();
    assert!(
        emit.status.success(),
        "{}",
        String::from_utf8_lossy(&emit.stderr)
    );
    let fast_code = std::fs::read_to_string(&fast_c).unwrap();
    assert!(fast_code.contains("#define ZEO_FLOAT_FAST 1"));
    assert!(!fast_code.contains("zeo_float_environment("));
    assert!(!fast_code.contains("zeo_f32_binary("));

    let cache = workspace.join("cache");
    let exe = workspace.executable();
    let strict_build = common::zeo_bin()
        .arg("build")
        .arg(&source)
        .arg("-o")
        .arg(&exe)
        .args(["--cache-dir"])
        .arg(&cache)
        .args([
            "--profile",
            "iteration",
            "--float-mode",
            "strict",
            "--explain",
        ])
        .output()
        .unwrap();
    assert!(
        strict_build.status.success(),
        "{}",
        String::from_utf8_lossy(&strict_build.stderr)
    );
    assert!(String::from_utf8_lossy(&strict_build.stderr).contains("float-mode=strict"));
    assert_eq!(workspace.run_exe().code(), Some(42));

    let fast_build = common::zeo_bin()
        .arg("build")
        .arg(&source)
        .arg("-o")
        .arg(&exe)
        .args(["--cache-dir"])
        .arg(&cache)
        .args([
            "--profile",
            "iteration",
            "--float-mode",
            "fast",
            "--explain",
        ])
        .output()
        .unwrap();
    assert!(
        fast_build.status.success(),
        "{}",
        String::from_utf8_lossy(&fast_build.stderr)
    );
    let fast_explain = String::from_utf8_lossy(&fast_build.stderr);
    assert!(fast_explain.contains("float-mode=fast"), "{fast_explain}");
    assert!(
        fast_explain.contains("object /input.zeo: compiled;"),
        "{fast_explain}"
    );
    assert_eq!(workspace.run_exe().code(), Some(42));

    let manifest = workspace.write_file(
        "package.toml",
        "manifest-version = 1\n[package]\nname = 'fast-fp-pkg'\nversion = '0.1.0'\nsource-root = 'src'\n[profiles.iteration]\nfloat-mode = 'fast'\n[targets.app]\nkind = 'executable'\nroot-module = 'app'\n",
    );
    workspace.write_file(
        "src/app/main.zeo",
        "fn sum(a: f64, b: f64) -> f64 { return a + b * 2.0; } fn main() -> i32 { if sum(1.0, 20.5) == 42.0 { return 42; } return 1; }",
    );
    let pkg_build = common::zeo_bin()
        .arg("build")
        .arg(&manifest)
        .arg("-o")
        .arg(&exe)
        .args(["--explain"])
        .output()
        .unwrap();
    assert!(
        pkg_build.status.success(),
        "{}",
        String::from_utf8_lossy(&pkg_build.stderr)
    );
    assert!(String::from_utf8_lossy(&pkg_build.stderr).contains("float-mode=fast"));
    assert_eq!(workspace.run_exe().code(), Some(42));

    let invalid = common::zeo_bin()
        .args(["build"])
        .arg(&source)
        .arg("-o")
        .arg(&exe)
        .args(["--float-mode", "relaxed"])
        .output()
        .unwrap();
    assert!(!invalid.status.success());
    assert!(
        String::from_utf8_lossy(&invalid.stderr).contains("unsupported float-mode"),
        "{invalid:?}"
    );
}
