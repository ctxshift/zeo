use crate::common::{self, Workspace};
use std::path::Path;
use std::process::Command;

#[test]
fn executes_native_integer_operations() {
    use std::fmt::Write as _;
    let workspace = Workspace::new("zeo-programs");
    let mut source = String::new();
    let mut calls = Vec::new();
    for ty in ["i8", "u8", "i16", "u16", "i32", "u32", "i64", "u64"] {
        let _ = writeln!(
            source,
            "fn check_{ty}(a: {ty}, b: {ty}) -> bool {{
            return a + b == 9 && a - b == 5 && a * b == 14 && a / b == 3 && a % b == 1
                && (a << b) == 28 && (a >> b) == 1 && (a & b) == 2 && (a | b) == 7
                && (a ^ b) == 5 && ~~a == a && 1 + 2 * 3 == a;
        }}"
        );
        calls.push(format!("check_{ty}(7, 2)"));
    }
    source.push_str("fn main() -> i32 {\n");
    for call in calls {
        let _ = writeln!(source, "if !({call}) {{ return 1; }}");
    }
    source.push_str("return 42; }");
    let source = workspace.source(&source);
    let build = workspace.build_program(&source);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run_exe().code(), Some(42));
}

#[test]
fn executes_explicit_integer_alternatives_across_profiles() {
    let workspace = Workspace::new("zeo-programs");
    let source = workspace.source(
        "fn edges(a: i64, b: u64, minimum: i64) -> bool {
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
        && signed(-64, 7) && unsigned(18446744073709551615) { return 42; } return 1; }",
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
            "{profile}: {}",
            String::from_utf8_lossy(&build.stderr)
        );
        assert_eq!(workspace.run_exe().code(), Some(42), "{profile}");
    }
}

#[test]
fn checks_long_logical_chains_without_exhausting_the_compiler_stack() {
    let workspace = Workspace::new("zeo-programs");
    for operator in ["&&", "||"] {
        let condition = vec!["true"; 100].join(&format!(" {operator} "));
        let source = workspace.source(&format!(
            "fn main() -> i32 {{ if {condition} {{ return 42; }} return 1; }}"
        ));
        let check = common::zeo_bin().arg("check").arg(source).output().unwrap();
        assert!(
            check.status.success(),
            "{operator}: {}",
            String::from_utf8_lossy(&check.stderr)
        );
    }
}

#[test]
fn guards_invalid_integer_operations_in_every_profile() {
    let cases = [
        (
            "i64",
            "a + b",
            "9223372036854775807",
            "1",
            "integer overflow",
        ),
        (
            "u64",
            "a + b",
            "18446744073709551615",
            "1",
            "integer overflow",
        ),
        ("u8", "a - b", "0", "1", "integer overflow"),
        ("i8", "a * b", "-128", "-1", "integer overflow"),
        (
            "i64",
            "a / b",
            "-9223372036854775808",
            "-1",
            "integer overflow",
        ),
        ("i32", "a / b", "7", "0", "division by zero"),
        ("u64", "a % b", "7", "0", "division by zero"),
        ("i64", "-a", "-9223372036854775808", "0", "integer overflow"),
        ("i8", "a << b", "-65", "1", "integer overflow"),
        ("u8", "a << b", "128", "1", "integer overflow"),
        ("i8", "a >> b", "-8", "-1", "invalid shift count"),
        ("u64", "a << b", "0", "64", "invalid shift count"),
        (
            "u8",
            "intrinsic.num.wrapping_shl(a, b)",
            "1",
            "8",
            "invalid shift count",
        ),
        (
            "i32",
            "intrinsic.num.saturating_div(a, b)",
            "1",
            "0",
            "division by zero",
        ),
    ];
    let workers = std::thread::available_parallelism()
        .map_or(1, std::num::NonZeroUsize::get)
        .min(8)
        .min(cases.len());
    let next = &std::sync::atomic::AtomicUsize::new(0);
    let cases_ref = &cases;
    std::thread::scope(|scope| {
        let handles = (0..workers)
            .map(|_| {
                scope.spawn(move || {
                    let workspace = Workspace::new("zeo-programs");
                    loop {
                        let idx = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        let Some(&(ty, expression, a, b, reason)) = cases_ref.get(idx) else {
                            break;
                        };
                        let source = workspace.source(&format!(
                            "fn edge(a: {ty}, b: {ty}) -> {ty} {{ return {expression}; }} fn main() -> i32 {{ edge({a}, {b}); return 42; }}"
                        ));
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
                                "{ty} {expression} {profile}: {}",
                                String::from_utf8_lossy(&build.stderr)
                            );
                            let run = Command::new(workspace.executable()).output().unwrap();
                            assert_eq!(
                                run.status.code(),
                                Some(101),
                                "{ty} {expression} {profile}"
                            );
                            assert!(
                                String::from_utf8_lossy(&run.stderr).contains(reason),
                                "{run:?}"
                            );
                        }
                    }
                })
            })
            .collect::<Vec<_>>();
        for handle in handles {
            handle.join().unwrap();
        }
    });
}

#[test]
fn infers_integer_values_independently_of_shift_counts() {
    let workspace = Workspace::new("zeo-programs");
    let source = workspace.source(
        "fn main() -> i32 {
        const count: u64 = 1;
        const x: u8 = 1 + (1 << count);
        const y: u8 = 1 + intrinsic.num.wrapping_shl(1, count);
        var result = intrinsic.num.checked_add(x, 1);
        result = intrinsic.num.checked_add(1, 1);
        const z: u8 = intrinsic.num.value_or(intrinsic.num.checked_add(1, 1), 0);
        if x == 3 && y == 3 && z == 2 && intrinsic.num.value_or(result, 0) == 2 { return 42; } return 1;
    }",
    );
    let build = workspace.build_program(&source);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run_exe().code(), Some(42));
}

#[test]
fn executes_emitted_integer_code_with_runtime_inputs() {
    let workspace = Workspace::new("zeo-programs");
    let generated = workspace.0.join("generated.c");
    for checks in ["on", "off"] {
        let emit = common::zeo_bin()
            .args(["emit-c", "tests/fixtures/native_integer_edges.zeo", "-o"])
            .arg(&generated)
            .args(["--runtime-checks", checks])
            .output()
            .unwrap();
        assert!(
            emit.status.success(),
            "{}",
            String::from_utf8_lossy(&emit.stderr)
        );
        // At the emit-c boundary, discover the emitted function's C name from its
        // public declaration rather than depending on the symbol hash algorithm.
        let code = std::fs::read_to_string(&generated).unwrap();
        let function = code
            .lines()
            .find_map(|line| {
                line.strip_prefix("int64_t ")
                    .filter(|rest| rest.contains('('))
            })
            .and_then(|line| line.split('(').next())
            .unwrap();
        let driver = workspace.write_file(
            "driver.c",
            &format!(
                r#"
        #define main zeo_test_entry
        #include "generated.c"
        #undef main
        #include <inttypes.h>
        int main(int argc, char **argv) {{
            if (argc != 4) return 2;
            int32_t operation = (int32_t)strtol(argv[1], NULL, 10);
            int64_t a = strtoll(argv[2], NULL, 10);
            int64_t b = strtoll(argv[3], NULL, 10);
            printf("%" PRId64 "\n", {function}(operation, a, b));
            return 0;
        }}
"#
            ),
        );
        let compiler = common::c_compiler();
        let msvc = Path::new(&compiler)
            .file_stem()
            .unwrap()
            .to_string_lossy()
            .to_ascii_lowercase();
        for optimized in [false, true] {
            let mut command = Command::new(&compiler);
            if matches!(msvc.as_str(), "cl" | "clang-cl") {
                command
                    .args([
                        "/nologo",
                        "/std:c11",
                        "/TC",
                        if optimized { "/O2" } else { "/Od" },
                    ])
                    .arg(format!("/Fo{}", workspace.0.join("driver.obj").display()))
                    .arg(format!("/Fe{}", workspace.executable().display()));
            } else {
                command
                    .args([
                        "-std=c11",
                        "-pedantic-errors",
                        if optimized { "-O3" } else { "-O0" },
                    ])
                    .arg("-o")
                    .arg(workspace.executable());
            }
            let build = command.arg(&driver).output().unwrap();
            assert!(build.status.success(), "{build:?}");
            for (arguments, expected) in [
                (["0", "40", "2"], Some("42")),
                (["0", "9223372036854775807", "1"], None),
                (["1", "-7", "2"], Some("-3")),
                (["1", "-9223372036854775808", "-1"], None),
                (["1", "7", "0"], None),
                (["2", "-9223372036854775808", "-1"], Some("0")),
                (["3", "-1", "63"], Some("-9223372036854775808")),
                (["3", "1", "63"], None),
                (["4", "-3", "1"], Some("-2")),
                (["4", "1", "64"], None),
                (["4", "1", "-1"], None),
                (
                    ["5", "9223372036854775807", "1"],
                    Some("-9223372036854775808"),
                ),
                (
                    ["6", "-9223372036854775808", "2"],
                    Some("-9223372036854775808"),
                ),
                (["7", "9223372036854775807", "1"], Some("42")),
            ] {
                if checks == "off" && expected.is_none() {
                    continue;
                }
                let output = Command::new(workspace.executable())
                    .args(arguments)
                    .output()
                    .unwrap();
                if let Some(expected) = expected {
                    assert!(output.status.success(), "{arguments:?}: {output:?}");
                    assert_eq!(
                        String::from_utf8_lossy(&output.stdout).trim(),
                        expected,
                        "{arguments:?}"
                    );
                } else {
                    assert_eq!(output.status.code(), Some(101), "{arguments:?}: {output:?}");
                    assert!(
                        String::from_utf8_lossy(&output.stderr).contains("Zeo panic:"),
                        "{output:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn executes_every_logical_integer_width() {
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
            "fn unsigned_{bits}(a: u{bits}) -> bool {{
            return intrinsic.num.wrapping_add(a, 1) == 0 && !intrinsic.num.is_ok(intrinsic.num.checked_add(a, 1))
                && intrinsic.num.saturating_add(a, 1) == a && a >> {} == 1;
        }}
        fn signed_{bits}(a: i{bits}, b: i{bits}) -> bool {{
            return a < 0 && a >> {} == -1 && intrinsic.num.wrapping_sub(b, -1) == a
                && !intrinsic.num.is_ok(intrinsic.num.checked_sub(b, -1)) && intrinsic.num.saturating_sub(b, -1) == b
                && intrinsic.num.wrapping_neg(a) == a;
        }}",
            bits - 1,
            bits - 1
        );
        calls.push(format!(
            "unsigned_{bits}({unsigned_max}) && signed_{bits}(-{sign}, {})",
            sign - 1
        ));
    }
    source.push_str("fn main() -> i32 {\n");
    for call in calls {
        let _ = writeln!(source, "if !({call}) {{ return 1; }}");
    }
    source.push_str("return 42; }");
    let source = workspace.source(&source);
    for checks in ["on", "off"] {
        let build = common::zeo_bin()
            .arg("build")
            .arg(&source)
            .arg("-o")
            .arg(workspace.executable())
            .args(["--runtime-checks", checks, "--no-cache"])
            .output()
            .unwrap();
        assert!(
            build.status.success(),
            "{}",
            String::from_utf8_lossy(&build.stderr)
        );
        assert_eq!(workspace.run_exe().code(), Some(42));
    }
}

#[test]
fn executes_host_index_types_with_target_layout_validation() {
    let workspace = Workspace::new("zeo-programs");
    let source = workspace.source(&format!(
        "fn indices(a: usize, b: isize) -> bool {{
        return intrinsic.num.wrapping_add(a, 1) == 0 && b < 0 && b >> {} == -1;
    }} fn main() -> i32 {{ if indices({}, {}) {{ return 42; }} return 1; }}",
        usize::BITS - 1,
        usize::MAX,
        isize::MIN
    ));
    let build = workspace.build_program(&source);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run_exe().code(), Some(42));
    let generated = workspace.0.join("indices.c");
    let emit = common::zeo_bin()
        .arg("emit-c")
        .arg(&source)
        .arg("-o")
        .arg(&generated)
        .output()
        .unwrap();
    assert!(emit.status.success());
    // Emulate an incompatible target index representation at the C boundary.
    let driver = workspace.write_file("wrong-target.c", "#include <stdint.h>\n#define uintptr_t uint8_t\n#define intptr_t int8_t\n#include \"indices.c\"\n");
    let compiler = common::c_compiler();
    let stem = Path::new(&compiler)
        .file_stem()
        .unwrap()
        .to_string_lossy()
        .to_ascii_lowercase();
    let mut command = Command::new(&compiler);
    if matches!(stem.as_str(), "cl" | "clang-cl") {
        command
            .args(["/nologo", "/std:c11", "/TC", "/c"])
            .arg(format!("/Fo{}", workspace.0.join("wrong.obj").display()));
    } else {
        command
            .args(["-std=c11", "-c", "-o"])
            .arg(workspace.0.join("wrong.o"));
    }
    let mismatch = command.arg(driver).output().unwrap();
    assert!(!mismatch.status.success());
    let messages = format!(
        "{}{}",
        String::from_utf8_lossy(&mismatch.stdout),
        String::from_utf8_lossy(&mismatch.stderr)
    );
    assert!(
        messages.contains("unsupported C target index width"),
        "{messages}"
    );
}

#[test]
fn executes_wide_products_division_and_cross_limb_shifts() {
    let workspace = Workspace::new("zeo-programs");
    let source = workspace.source("fn unsigned(a: u128, limb: u128, half: u128) -> bool {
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
    }");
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
fn rejects_out_of_range_logical_integer_literals() {
    let workspace = Workspace::new("zeo-programs");
    for (ty, value) in [
        ("i1", "1"),
        ("u1", "2"),
        ("i7", "-65"),
        ("u24", "16777216"),
        ("i128", "170141183460469231731687303715884105728"),
        ("i128", "-170141183460469231731687303715884105729"),
        ("u128", "340282366920938463463374607431768211456"),
    ] {
        let source = workspace.source(&format!(
            "fn main() -> i32 {{ const x: {ty} = {value}; return 0; }}"
        ));
        let result = common::zeo_bin()
            .arg("emit-c")
            .arg(source)
            .arg("-o")
            .arg(workspace.0.join("invalid.c"))
            .output()
            .unwrap();
        assert!(!result.status.success());
        assert!(
            String::from_utf8_lossy(&result.stderr).contains(&format!("outside {ty} range")),
            "{result:?}"
        );
    }
}

#[test]
fn configures_runtime_checks_independently_of_profiles() {
    let workspace = Workspace::new("zeo-programs");
    let source = workspace.source("fn main() -> i32 { const a: i32 = 40; return a + 2; }");
    for profile in ["debug", "iteration", "shipping"] {
        for checks in ["off", "on"] {
            let output = common::zeo_bin()
                .arg("build")
                .arg(&source)
                .arg("-o")
                .arg(workspace.executable())
                .args([
                    "--profile",
                    profile,
                    "--runtime-checks",
                    checks,
                    "--explain",
                ])
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            assert!(
                String::from_utf8_lossy(&output.stderr)
                    .contains(&format!("runtime-checks={checks}"))
            );
            if checks == "on" {
                let reasons = String::from_utf8_lossy(&output.stderr);
                assert!(reasons.contains("profile changed"), "{reasons}");
                assert!(reasons.contains("object /input.zeo: compiled"), "{reasons}");
            }
            assert_eq!(workspace.run_exe().code(), Some(42));
        }
    }
}

#[test]
fn emits_unchecked_arithmetic_without_implicit_guards() {
    let workspace = Workspace::new("zeo-programs");
    let source = workspace.source("fn main() -> i32 { const a: i64 = -7; const b: i128 = -7; if a / 2 != -3 || b / 2 != -3 { return 1; } return 42; }");
    let generated = workspace.0.join("unchecked.c");
    let output = common::zeo_bin()
        .arg("emit-c")
        .arg(&source)
        .arg("-o")
        .arg(&generated)
        .args(["--runtime-checks", "off"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let code = std::fs::read_to_string(generated).unwrap();
    // The public emitted-C boundary must not call panic guards for ordinary
    // arithmetic, even before the downstream C optimizer runs.
    let bodies = code.split_once("#line ").unwrap().1;
    assert!(!bodies.contains("require_number"), "{bodies}");
}

#[test]
fn emits_direct_unsigned_constant_shifts_and_truncations() {
    let workspace = Workspace::new("zeo-programs");
    let source = workspace.source(
        "fn main() -> i32 {
        const value: u32 = 0x12345678;
        var count: u32 = 8;
        const fixed = value >> 8;
        const dynamic = value >> count;
        const low = intrinsic.num.truncate(u8, value);
        if fixed != 0x123456 || dynamic != fixed || low != 0x78 { return 1; }
        return 42;
    }",
    );
    let generated = workspace.0.join("direct.c");
    let emit = common::zeo_bin()
        .arg("emit-c")
        .arg(&source)
        .arg("-o")
        .arg(&generated)
        .output()
        .unwrap();
    assert!(emit.status.success(), "{emit:?}");
    let code = std::fs::read_to_string(generated).unwrap();
    let bodies = code.split_once("#line ").unwrap().1;
    assert!(bodies.contains(" >> "), "{bodies}");
    assert_eq!(
        bodies.matches("zeo_require_number(zeo_calculate").count(),
        1
    );
    assert!(!bodies.contains("zeo_convert_integer"), "{bodies}");
    let build = workspace.build_program(&source);
    assert!(build.status.success(), "{build:?}");
    assert_eq!(workspace.run_exe().code(), Some(42));
}

#[test]
fn preserves_explicit_numeric_contracts_in_unchecked_builds() {
    let workspace = Workspace::new("zeo-programs");
    let source = workspace.source("fn main() -> i32 {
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
    }");
    for profile in ["debug", "shipping"] {
        let output = common::zeo_bin()
            .arg("build")
            .arg(&source)
            .arg("-o")
            .arg(workspace.executable())
            .args([
                "--profile",
                profile,
                "--runtime-checks",
                "off",
                "--no-cache",
            ])
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        assert_eq!(workspace.run_exe().code(), Some(42));
    }
    for expression in [
        "intrinsic.num.wrapping_div(7, 0)",
        "intrinsic.num.wrapping_shl(1, 32)",
    ] {
        let source = workspace.source(&format!("fn main() -> i32 {{ return {expression}; }}"));
        let output = common::zeo_bin()
            .arg("build")
            .arg(source)
            .arg("-o")
            .arg(workspace.executable())
            .args(["--runtime-checks", "off", "--no-cache"])
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        assert_eq!(workspace.run_exe().code(), Some(101));
    }
}

#[test]
fn validates_runtime_check_configuration_and_cli_precedence() {
    let workspace = Workspace::new("zeo-programs");
    let base = "manifest-version = 1\n[package]\nname = 'sample'\nversion = '0.1.0'\nsource-root = 'src'\n[targets.app]\nkind = 'executable'\nroot-module = ''\n";
    workspace.write_file(
        "src/main.zeo",
        "fn main() -> i32 { const a: i32 = 40; return a + 2; }",
    );
    for (setting, override_value, guarded) in [
        (false, None, false),
        (false, Some("on"), true),
        (true, Some("off"), false),
    ] {
        let manifest = workspace.write_file(
            "package.toml",
            &format!("{base}[profiles.debug]\nruntime-checks = {setting}\n"),
        );
        let output_dir = workspace.0.join(format!("c-{setting}-{guarded}"));
        let mut command = common::zeo_bin();
        command
            .arg("emit-c")
            .arg(manifest)
            .arg("-o")
            .arg(&output_dir);
        if let Some(value) = override_value {
            command.args(["--runtime-checks", value]);
        }
        let output = command.output().unwrap();
        assert!(output.status.success(), "{output:?}");
        let generated = std::fs::read_dir(output_dir)
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        let code = std::fs::read_to_string(generated).unwrap();
        assert_eq!(
            code.split_once("#line ")
                .unwrap()
                .1
                .contains("require_number"),
            guarded
        );
    }
    let manifest = workspace.write_file(
        "package.toml",
        &format!("{base}[profiles.debug]\nruntime-checks = 'off'\n"),
    );
    assert!(!workspace.build_program(&manifest).status.success());
    let source = workspace.source("fn main() -> i32 { return true; }");
    for value in ["off", "invalid"] {
        let output = common::zeo_bin()
            .arg("emit-c")
            .arg(&source)
            .arg("-o")
            .arg(workspace.0.join("invalid.c"))
            .args(["--runtime-checks", value])
            .output()
            .unwrap();
        assert!(!output.status.success());
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(
            error.contains(if value == "off" {
                "expected i32"
            } else {
                "expects on or off"
            }),
            "{error}"
        );
    }
}

#[test]
fn loose_numeric_results_and_float_bits_preserve_values_and_types() {
    let workspace = Workspace::new("loose-numeric");
    let source = workspace.source(
        "fn roundtrip(a: u32, b: u64, n: i32) -> bool {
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
        }",
    );
    let build = workspace.build_program(&source);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run_exe().code(), Some(42));
    for expression in [
        "intrinsic.num.exact(bool, 42)",
        "intrinsic.num.is_ok(3)",
        "intrinsic.num.value_or(intrinsic.num.exact(u8, 1), true)",
        "intrinsic.num.to_bits(1)",
        "intrinsic.num.from_bits(i32, 0)",
        "intrinsic.num.from_bits(f32, 0x100000000)",
        "intrinsic.num.from_bits(f64, true)",
        "intrinsic.num.from_bits(f64)",
    ] {
        let source = workspace.source(&format!(
            "fn main() -> i32 {{ const x = {expression}; return 0; }}"
        ));
        let result = common::zeo_bin().arg("check").arg(source).output().unwrap();
        assert_eq!(result.status.code(), Some(1), "{expression}");
    }
}
