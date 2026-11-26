use super::GenericsExt;
use crate::common::{self, Workspace};
use std::process::Command;

#[test]
fn evaluates_typed_functions_at_compile_time() {
    let workspace = Workspace::new("zeo-generics");
    let result = workspace.compile(
        r"
fn sum(n: i32) -> i32 {
    var total = 0;
    var i = 0;
    while i < n { total = total + i; i = i + 1; }
    return total;
}
fn main() -> i32 { return intrinsic.comptime.eval(sum(7)) + 21; }
",
        "build",
    );
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert_eq!(
        Command::new(workspace.0.join("out.exe"))
            .status()
            .unwrap()
            .code(),
        Some(42)
    );
}

#[test]
fn tracks_comptime_inputs_targets_and_execution_limits() {
    let workspace = Workspace::new("zeo-generics");
    let source = workspace.0.join("main.zeo");
    let input = workspace.0.join("answer.txt");
    common::write_source(&input, "10").unwrap();
    common::write_source(&source, "fn calculate() -> i32 { return intrinsic.comptime.input.answer() + intrinsic.comptime.pointer_bits(); } fn main() -> i32 { return intrinsic.comptime.eval(calculate()); }").unwrap();
    let build = |bits: &str, options: &[&str]| {
        common::zeo_bin()
            .arg("build")
            .arg(&source)
            .arg("-o")
            .arg(workspace.0.join("out.exe"))
            .args(["--target-pointer-bits", bits, "--comptime-input"])
            .arg(format!("answer={}", input.display()))
            .args(options)
            .output()
            .unwrap()
    };
    for (bits, contents, expected) in [("32", "10", 42), ("64", "10", 74), ("64", "11", 75)] {
        common::write_source(&input, contents).unwrap();
        let output = build(bits, &[]);
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            Command::new(workspace.0.join("out.exe"))
                .status()
                .unwrap()
                .code(),
            Some(expected)
        );
    }
    for (option, expected) in [
        ("--comptime-steps", "step limit"),
        ("--comptime-memory", "memory limit"),
        ("--comptime-ms", "time limit"),
    ] {
        let output = build("64", &[option, "0"]);
        assert!(
            !output.status.success() && String::from_utf8_lossy(&output.stderr).contains(expected),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            Command::new(workspace.0.join("out.exe"))
                .status()
                .unwrap()
                .code(),
            Some(75)
        );
    }
    assert!(build("64", &[]).status.success());
}

#[test]
fn rejects_invalid_comptime_arithmetic_and_runtime_effects() {
    for (source, expected) in [
        (
            "fn bad(x: u8) -> u8 { return x + 1; } fn main() -> i32 { const value = intrinsic.comptime.eval(bad(255)); return 0; }",
            "overflow",
        ),
        (
            "fn bad(x: i32) -> i32 { return 1 / x; } fn main() -> i32 { return intrinsic.comptime.eval(bad(0)); }",
            "division by zero",
        ),
        (
            "fn bad() -> i32 { return bad(); } fn main() -> i32 { return intrinsic.comptime.eval(bad()); }",
            "call depth limit",
        ),
        (
            "fn bad() -> i32 { while true {} return 0; } fn main() -> i32 { return intrinsic.comptime.eval(bad()); }",
            "limit exceeded",
        ),
        (
            "fn main() -> i32 { const x = 42; return intrinsic.comptime.eval(x); }",
            "runtime locals",
        ),
        (
            "fn main() -> i32 { return intrinsic.comptime.input.secret(); }",
            "undeclared comptime input",
        ),
        (
            "fn non_scalar() -> i32 { var pair = (41, 1); return pair.0 + pair.1; } fn main() -> i32 { return intrinsic.comptime.eval(non_scalar()); }",
            "not eligible",
        ),
        (
            "fn main() -> i32 { return intrinsic.comptime.eval(intrinsic.num.wrapping_div(1, 0)); }",
            "division by zero",
        ),
        (
            "fn bad_shift(x: u8) -> u8 { return intrinsic.num.wrapping_shl(x, 8); } fn main() -> i32 { const x = intrinsic.comptime.eval(bad_shift(1)); return 0; }",
            "shift count",
        ),
        (
            "fn bad_conv(v: i32) -> u8 { return intrinsic.num.assert_exact(u8, v); } fn main() -> i32 { const x = intrinsic.comptime.eval(bad_conv(-1)); return 0; }",
            "conversion failed",
        ),
    ] {
        let workspace = Workspace::new("zeo-generics");
        let output = workspace.compile(source, "emit-c");
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(
            !output.status.success() && error.contains(expected),
            "expected {expected}: {error}"
        );
    }
}

#[test]
fn preserves_comptime_integer_widths_and_short_circuiting() {
    let workspace = Workspace::new("zeo-generics");
    let output = workspace.compile(
        r"
fn inverse(x: u8) -> u8 { return ~x; }
fn remainder(x: i8) -> i8 { return x % -1; }
fn safe(x: i32) -> bool { return x == 0 || 1 / x == 1; }
fn main() -> i32 {
    if intrinsic.comptime.eval(inverse(0)) != 255 { return 1; }
    if intrinsic.comptime.eval(remainder(-128)) != 0 { return 2; }
    if !intrinsic.comptime.eval(safe(0)) { return 3; }
    return 42;
}
",
        "build",
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        Command::new(workspace.0.join("out.exe"))
            .status()
            .unwrap()
            .code(),
        Some(42)
    );
    let bad = workspace.compile("fn shift(x: u8, n: i32) -> u8 { return x >> n; } fn main() -> i32 { const x = intrinsic.comptime.eval(shift(1, 8)); return 0; }", "emit-c");
    assert!(
        !bad.status.success() && String::from_utf8_lossy(&bad.stderr).contains("shift count"),
        "{}",
        String::from_utf8_lossy(&bad.stderr)
    );
}

#[test]
fn runs_the_combined_generics_and_comptime_example() {
    let workspace = Workspace::new("zeo-generics");
    let source = include_str!("../../../examples/generics_comptime.zeo");
    let output = workspace.compile(source, "build");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        Command::new(workspace.0.join("out.exe"))
            .status()
            .unwrap()
            .code(),
        Some(42)
    );
    let shipping = common::zeo_bin()
        .arg("build")
        .arg(workspace.0.join("main.zeo"))
        .arg("-o")
        .arg(workspace.0.join("shipping.exe"))
        .args(["--profile", "shipping", "--runtime-checks", "off"])
        .output()
        .unwrap();
    assert!(
        shipping.status.success(),
        "{}",
        String::from_utf8_lossy(&shipping.stderr)
    );
    assert_eq!(
        Command::new(workspace.0.join("shipping.exe"))
            .status()
            .unwrap()
            .code(),
        Some(42)
    );
}

#[test]
fn evaluates_deterministic_numeric_primitives_in_comptime() {
    let workspace = Workspace::new("zeo-generics");
    let output = workspace.compile(
        r"
fn num_ops(a: u8, b: i8) -> i32 {
    var zero_u8: u8 = 0;
    var ten_u8: u8 = 10;
    var one_i32: i32 = 1;
    var neg_one_i32: i32 = -1;
    var twelve_i32: i32 = 12;
    var s16: i16 = 258;
    var w1 = intrinsic.num.wrapping_add(a, 1);
    var w2 = intrinsic.num.wrapping_sub(zero_u8, 1);
    var w3 = intrinsic.num.wrapping_div(b, -1);
    var s1 = intrinsic.num.saturating_add(a, 10);
    var s2 = intrinsic.num.saturating_sub(zero_u8, 5);
    var s3 = intrinsic.num.saturating_neg(b);
    var c1 = intrinsic.num.checked_add(a, 1);
    var c2 = intrinsic.num.checked_mul(ten_u8, 20);
    var c3 = intrinsic.num.checked_div(one_i32, 0);
    if intrinsic.num.is_ok(c1) || !intrinsic.num.is_ok(c2) || intrinsic.num.is_ok(c3) {
        return 1;
    }
    var ok_sum = intrinsic.num.value_or(c2, 0);
    var bad_sum = intrinsic.num.value_or(c1, 7);
    var t1 = intrinsic.num.truncate(u8, s16);
    var e1 = intrinsic.num.exact(u8, neg_one_i32);
    var e2 = intrinsic.num.exact(u8, twelve_i32);
    if intrinsic.num.is_ok(e1) || !intrinsic.num.is_ok(e2) {
        return 2;
    }
    var e2_val = intrinsic.num.value_or(e2, 0);
    var neg_zero: f64 = -0.0;
    if !intrinsic.num.signbit(neg_zero) || intrinsic.num.is_nan(neg_zero) || intrinsic.num.is_inf(neg_zero) {
        return 3;
    }
    var f_round: f64 = 3.75;
    var r1 = intrinsic.num.value_or(intrinsic.num.round(i32, f_round, intrinsic.num.toward_zero), 0);
    var fma_val = intrinsic.num.fma(2.0, 3.0, 4.0);
    var fma_int = intrinsic.num.value_or(intrinsic.num.exact(i32, fma_val), 0);
    if w1 != 0 || w2 != 255 || w3 != -128 || s1 != 255 || s2 != 0 || s3 != 127 {
        return 4;
    }
    if ok_sum != 200 || bad_sum != 7 || t1 != 2 || e2_val != 12 || r1 != 3 || fma_int != 10 {
        return 5;
    }
    return 42;
}
fn main() -> i32 {
    return intrinsic.comptime.eval(num_ops(255, -128));
}
",
        "build",
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        Command::new(workspace.0.join("out.exe"))
            .status()
            .unwrap()
            .code(),
        Some(42)
    );
}

#[test]
fn unifies_checked_numeric_results_with_option_and_float_comptime() {
    let workspace = Workspace::new("zeo-generics");
    let output = workspace.compile(
        r"
static OPT_OK: Option<i32> = intrinsic.num.checked_add(10, 5);
static OPT_OVERFLOW: Option<u8> = intrinsic.num.checked_add(255, 1);

fn scale_f64(x: f64, y: f64) -> f64 {
    return intrinsic.num.fma(x, y, 0.25);
}

fn scale_f32(x: f32) -> f32 {
    return x * 2.0 + 0.5;
}

fn match_opt(opt: Option<i32>) -> i32 {
    match opt {
        Option.Some(v) => { return v; }
        Option.None => { return -1; }
    }
}

fn comptime_match(a: u8, b: u8) -> i32 {
    var sum: Option<u8> = intrinsic.num.checked_add(a, b);
    match sum {
        Option.Some(v) => { return intrinsic.num.assert_exact(i32, v); }
        Option.None => { return 9; }
    }
}

fn main() -> i32 {
    const cf64: f64 = intrinsic.comptime.eval(scale_f64(1.5, 2.5));
    const cf32: f32 = intrinsic.comptime.eval(scale_f32(1.25));
    const cmatch: i32 = intrinsic.comptime.eval(comptime_match(250, 10) + comptime_match(3, 4));
    if cf64 != 4.0 || cf32 != 3.0 || cmatch != 16 {
        return 1;
    }

    if !intrinsic.num.is_ok(OPT_OK) || intrinsic.num.is_ok(OPT_OVERFLOW) {
        return 2;
    }
    if match_opt(OPT_OK) != 15 || intrinsic.num.value_or(OPT_OK, 0) != 15 {
        return 3;
    }

    var x: i32 = 20;
    var y: i32 = 0;
    var ok_add: Option<i32> = intrinsic.num.checked_add(x, 7);
    if match_opt(ok_add) != 27 || match_opt(intrinsic.num.checked_div(x, y)) != -1 {
        return 4;
    }

    var explicit_some: Option<i32> = Option.Some(8);
    var explicit_none: Option<i32> = Option.None;
    if !intrinsic.num.is_ok(explicit_some) || intrinsic.num.is_ok(explicit_none) {
        return 5;
    }
    if intrinsic.num.value_or(explicit_some, 0) != 8 || intrinsic.num.value_or(explicit_none, 6) != 6 {
        return 6;
    }

    var conv_ok: Option<f64> = intrinsic.num.exact(f64, x);
    var conv_bad: Option<u8> = intrinsic.num.exact(u8, -1);
    var rounded: Option<i32> = intrinsic.num.round(i32, 3.75, intrinsic.num.toward_zero);
    var conv_sum: i32 = 0;
    match conv_ok {
        Option.Some(f) => {
            if f != 20.0 {
                return 7;
            }
        }
        Option.None => { return 8; }
    }
    match conv_bad {
        Option.Some(_) => { return 9; }
        Option.None => { conv_sum = conv_sum + 1; }
    }
    match rounded {
        Option.Some(n) => { conv_sum = conv_sum + n; }
        Option.None => { return 10; }
    }
    if conv_sum != 4 {
        return 11;
    }

    return 42;
}
",
        "build",
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        Command::new(workspace.0.join("out.exe"))
            .status()
            .unwrap()
            .code(),
        Some(42)
    );

    let rejected = workspace.compile(
        "fn main() -> i32 { const bad = intrinsic.comptime.eval(intrinsic.num.checked_add(1, 2)); return 0; }",
        "emit-c",
    );
    assert!(
        !rejected.status.success()
            && String::from_utf8_lossy(&rejected.stderr)
                .contains("comptime currently returns an integer, float, boolean, raw pointer, callback, or fixed-size array"),
        "{}",
        String::from_utf8_lossy(&rejected.stderr)
    );
}

#[test]
fn supports_comptime_if_and_target_queries() {
    let workspace = Workspace::new("zeo-comptime-if");
    let source = r#"
const IS_HOST: bool = intrinsic.comptime.is_host();
const IS_WASM: bool = intrinsic.comptime.is_wasm();
const IS_WASI: bool = intrinsic.comptime.is_wasi();
const IS_FREESTANDING: bool = intrinsic.comptime.is_freestanding();
const IS_WINDOWS: bool = intrinsic.comptime.is_windows();
const IS_UNIX: bool = intrinsic.comptime.is_unix();
const IS_LINUX: bool = intrinsic.comptime.is_linux();
const IS_MACOS: bool = intrinsic.comptime.is_macos();
const SINGLE_THREADED: bool = intrinsic.comptime.single_threaded();
const HAS_ATOMICS: bool = intrinsic.comptime.has_atomics();
const PTR_IS_64: bool = intrinsic.comptime.pointer_bits() == 64;
const COMPTIME_VAL: i32 = comptime if IS_HOST && !IS_WASM { 11 } else { nonexistent_const_branch };
const ARCH_NAME: Text = comptime if PTR_IS_64 { "64bit" } else { "32bit" };

fn select_val<comptime FLAG: bool>(x: i32) -> i32 {
    comptime if FLAG {
        return x + 10;
    } else {
        return x + 20;
    }
}

fn select_expr<comptime FLAG: bool>() -> i32 {
    return comptime if FLAG { 7 } else { 9 };
}

fn eval_atomics_probe() -> i32 {
    if intrinsic.comptime.has_atomics() || !intrinsic.comptime.has_atomics() {
        return 2;
    }
    return 0;
}

fn with_block_defer() -> i32 {
    var acc: i32 = 0;
    const bonus = comptime if IS_HOST {
        var tmp: i32 = 4;
        defer { acc = acc + 1; }
        tmp = tmp + 2;
        tmp
    } else {
        nonexistent_dead_call()
    };
    return bonus + acc;
}

fn main() -> i32 {
    if !IS_HOST || IS_WASM || IS_WASI || IS_FREESTANDING || SINGLE_THREADED {
        return 1;
    }
    if IS_WINDOWS == IS_UNIX {
        return 2;
    }
    if IS_LINUX && IS_MACOS {
        return 3;
    }
    const local_flag = intrinsic.comptime.is_host() && !intrinsic.comptime.is_wasm();
    var sum: i32 = COMPTIME_VAL;
    comptime if local_flag {
        sum = sum + 3;
    } else if false {
        sum = nonexistent_else_if();
    } else comptime if false {
        sum = nonexistent_else_comptime_if();
    } else {
        sum = nonexistent_else();
    }
    comptime if false {
        dead_no_else_stmt();
    }
    const os_bonus = comptime if IS_WINDOWS {
        1
    } else if IS_LINUX || IS_MACOS || IS_UNIX {
        1
    } else {
        bad_dead_branch()
    };
    const a_true = select_val::<comptime true>(5);
    const a_false = select_val::<comptime false>(5);
    const e_true = select_expr::<comptime true>();
    const e_false = select_expr::<comptime false>();
    const b = with_block_defer();
    const expected_bits = intrinsic.comptime.eval(eval_atomics_probe());
    if intrinsic.text.len(ARCH_NAME) != 5 {
        return 4;
    }
    // sum = 11 + 3 = 14; a_true = 15; a_false = 25; e_true = 7; e_false = 9; b = 7; os_bonus = 1; expected_bits = 2
    // 14 + 15 + 25 + 7 + 9 + 7 + 1 + 2 = 80
    if HAS_ATOMICS != intrinsic.comptime.has_atomics() || sum + a_true + a_false + e_true + e_false + b + os_bonus + expected_bits != 80 {
        return 5;
    }
    return 42;
}
"#;
    let output = workspace.compile(source, "build");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        Command::new(workspace.0.join("out.exe"))
            .status()
            .unwrap()
            .code(),
        Some(42)
    );

    let bad_cond = workspace.compile(
        "fn check(flag: bool) -> i32 { comptime if flag { return 1; } else { return 2; } } fn main() -> i32 { return check(true); }",
        "emit-c",
    );
    assert!(
        !bad_cond.status.success()
            && String::from_utf8_lossy(&bad_cond.stderr)
                .contains("comptime if requires a compile-time boolean condition"),
        "{}",
        String::from_utf8_lossy(&bad_cond.stderr)
    );

    let bad_bare = workspace.compile(
        "fn main() -> i32 { if comptime.is_wasm() { return 1; } return 0; }",
        "emit-c",
    );
    assert!(
        !bad_bare.status.success()
            && String::from_utf8_lossy(&bad_bare.stderr)
                .contains("unqualified intrinsic namespace 'comptime'"),
        "{}",
        String::from_utf8_lossy(&bad_bare.stderr)
    );

    let bad_args = workspace.compile(
        "fn main() -> i32 { if intrinsic.comptime.is_wasm(1) { return 1; } return 0; }",
        "emit-c",
    );
    assert!(
        !bad_args.status.success()
            && String::from_utf8_lossy(&bad_args.stderr)
                .contains("comptime property expects no arguments"),
        "{}",
        String::from_utf8_lossy(&bad_args.stderr)
    );
}

#[test]
fn unsigned_bit_operations_match_at_runtime_and_comptime() {
    use std::fmt::Write as _;
    let mut source = String::from("use intrinsic; ");
    let mut main = String::from(
        "fn main() -> i32 { const rotated: u8 = intrinsic.num.rotate_left(1, 2); if rotated != 4 { return 1; }",
    );
    for (name, width) in [
        ("u8", 8),
        ("u16", 16),
        ("u32", 32),
        ("u64", 64),
        ("usize", usize::BITS),
    ] {
        let high = 1_u64 << (width - 1);
        let swap = 1_u64 << (width - 8);
        write!(
            source,
            "fn check_{name}(one: {name}, zero: {name}) -> bool {{
            return intrinsic.num.leading_zeros(zero) == {width} && intrinsic.num.trailing_zeros(zero) == {width}
                && intrinsic.num.leading_zeros(one) == {width} - 1 && intrinsic.num.count_ones(one) == 1
                && intrinsic.num.rotate_right(one, {width} + 1) == {high}
                && intrinsic.num.trailing_zeros(intrinsic.num.rotate_right(one, 1)) == {width} - 1
                && intrinsic.num.rotate_left(one, {width}) == one
                && intrinsic.num.rotate_left(one, 4294967295) == {high}
                && intrinsic.num.byte_swap(one) == {swap}; }}"
        )
        .unwrap();
        write!(
            main,
            "if !check_{name}(1, 0) || !intrinsic.comptime.eval(check_{name}(1, 0)) {{ return 1; }}"
        )
        .unwrap();
    }
    main.push_str("return 42; }");
    source.push_str(&main);
    Workspace::new("zeo-bitops").run_program(&source);
}
